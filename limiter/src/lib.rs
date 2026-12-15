//! Gain + look-ahead brickwall limiter as a VST 2.x plugin for Equalizer APO.
//!
//! Written against the raw VST2 ABI so it has no dependencies. It runs inside
//! audiodg.exe, so the audio path never allocates, never panics on purpose and
//! never touches the file system.
//!
//! Parameters (normalized 0..1, as Equalizer APO passes them):
//!   Gain: 0..1 maps to 0..+12 dB of boost.
//!   Comp: 0..1 amount of compression (raises quiet parts, tames loud ones).
//!   Punch: 0..1 transient lift, up to +10 dB on the attack of short sounds.
//!   Dir: 0..1 widens the left/right level difference above 1 kHz. Timing
//!        between the ears is left alone, so game HRTF cues stay intact.
//!
//! Signal path: gain -> compressor -> punch -> dir -> look-ahead limiter.

use std::ffi::c_void;
use std::ptr;

const MAGIC: i32 = 0x5673_7450; // 'VstP'
const FLAG_CAN_REPLACING: i32 = 1 << 4;

const EFF_OPEN: i32 = 0;
const EFF_CLOSE: i32 = 1;
const EFF_GET_PARAM_LABEL: i32 = 6;
const EFF_GET_PARAM_DISPLAY: i32 = 7;
const EFF_GET_PARAM_NAME: i32 = 8;
const EFF_SET_SAMPLE_RATE: i32 = 10;
const EFF_MAINS_CHANGED: i32 = 12;
const EFF_CAN_BE_AUTOMATED: i32 = 26;
const EFF_GET_EFFECT_NAME: i32 = 45;
const EFF_GET_VENDOR_STRING: i32 = 47;
const EFF_GET_PRODUCT_STRING: i32 = 48;
const EFF_GET_VENDOR_VERSION: i32 = 49;
const EFF_GET_VST_VERSION: i32 = 58;

const CHANNELS: usize = 8;
const MAX_GAIN_DB: f32 = 12.0;
const CEILING: f32 = 0.891_250_9; // -1 dBFS
const LOOKAHEAD_S: f32 = 0.002;
const RELEASE_S: f32 = 0.12;
const MAX_LOOKAHEAD: usize = 2048; // enough for 2 ms at 768 kHz

const COMP_THRESHOLD_DB: f32 = -20.0;
const COMP_KNEE_DB: f32 = 6.0;
const COMP_MAX_RATIO_EXTRA: f32 = 3.0; // ratio = 1 + 3 * amount, so up to 4:1
const COMP_MAX_MAKEUP_DB: f32 = 10.0;
const COMP_ATTACK_S: f32 = 0.008;
const COMP_RELEASE_S: f32 = 0.25;

const PUNCH_MAX_DB: f32 = 10.0;
const DIR_FC: f32 = 1000.0;
const DIR_MAX_DB: f32 = 10.0;
const DIR_MAX_STRENGTH: f32 = 2.0; // Dir 1.0 = difference pushed out 2x

const PARAMS: [&str; 4] = ["Gain", "Comp", "Punch", "Dir"];

fn coeff(seconds: f32, sr: f32) -> f32 {
    (-1.0 / (seconds * sr)).exp()
}

fn valid_sr(sample_rate: f32) -> f32 {
    if sample_rate.is_finite() && sample_rate >= 8000.0 { sample_rate } else { 48000.0 }
}

/// Transient shaper: compares a fast and a slow envelope of the linked peak
/// and lifts the gain while the fast one leads, i.e. on attacks.
struct Punch {
    fast: f32,
    slow: f32,
    fa: f32,
    sa: f32,
    rel: f32,
}

impl Punch {
    fn new(sr: f32) -> Self {
        let mut p = Punch { fast: 0.0, slow: 0.0, fa: 0.0, sa: 0.0, rel: 0.0 };
        p.configure(sr);
        p
    }
    fn configure(&mut self, sr: f32) {
        let sr = valid_sr(sr);
        self.fa = coeff(0.001, sr);
        self.sa = coeff(0.025, sr);
        self.rel = coeff(0.04, sr);
        self.fast = 0.0;
        self.slow = 0.0;
    }
    #[inline]
    fn tick(&mut self, frame: &mut [f32; CHANNELS], amount: f32) {
        if amount <= 0.0 {
            return;
        }
        let mut pk = 0.0f32;
        for &s in frame.iter() {
            pk = pk.max(s.abs());
        }
        let c = if pk > self.fast { self.fa } else { self.rel };
        self.fast = c * self.fast + (1.0 - c) * pk;
        let c = if pk > self.slow { self.sa } else { self.rel };
        self.slow = c * self.slow + (1.0 - c) * pk;
        let db = (20.0 * ((self.fast + 1e-6) / (self.slow + 1e-6)).log10()).max(0.0) * amount;
        let g = 10f32.powf(db.min(PUNCH_MAX_DB * amount) / 20.0);
        for s in frame.iter_mut() {
            *s *= g;
        }
    }
}

/// Interaural level expander on channels 0 (L) and 1 (R). Splits each side
/// at 1 kHz, follows the level of the highs on each side and pushes the two
/// further apart. Lows and all timing pass through untouched.
struct Dir {
    lp: [f32; 2],
    env: [f32; 2],
    a_lp: f32,
    att: f32,
    rel: f32,
}

impl Dir {
    fn new(sr: f32) -> Self {
        let mut d = Dir { lp: [0.0; 2], env: [0.0; 2], a_lp: 0.0, att: 0.0, rel: 0.0 };
        d.configure(sr);
        d
    }
    fn configure(&mut self, sr: f32) {
        let sr = valid_sr(sr);
        self.a_lp = (-2.0 * std::f32::consts::PI * DIR_FC / sr).exp();
        self.att = coeff(0.005, sr);
        self.rel = coeff(0.06, sr);
        self.lp = [0.0; 2];
        self.env = [0.0; 2];
    }
    #[inline]
    fn tick(&mut self, frame: &mut [f32; CHANNELS], amount: f32) {
        if amount <= 0.0 {
            return;
        }
        let mut hi = [0.0f32; 2];
        for c in 0..2 {
            self.lp[c] = self.a_lp * self.lp[c] + (1.0 - self.a_lp) * frame[c];
            hi[c] = frame[c] - self.lp[c];
            let a = hi[c].abs();
            let k = if a > self.env[c] { self.att } else { self.rel };
            self.env[c] = k * self.env[c] + (1.0 - k) * a;
        }
        let diff = (20.0 * ((self.env[0] + 1e-7) / (self.env[1] + 1e-7)).log10()).clamp(-30.0, 30.0);
        let g = (diff * amount * DIR_MAX_STRENGTH / 2.0).clamp(-DIR_MAX_DB, DIR_MAX_DB);
        let gl = 10f32.powf(g / 20.0);
        frame[0] = self.lp[0] + hi[0] * gl;
        frame[1] = self.lp[1] + hi[1] / gl;
    }
}

type Dispatcher = extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
type Process = extern "C" fn(*mut AEffect, *mut *mut f32, *mut *mut f32, i32);
type ProcessDouble = extern "C" fn(*mut AEffect, *mut *mut f64, *mut *mut f64, i32);
type SetParameter = extern "C" fn(*mut AEffect, i32, f32);
type GetParameter = extern "C" fn(*mut AEffect, i32) -> f32;
type HostCallback = extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;

#[repr(C)]
pub struct AEffect {
    magic: i32,
    dispatcher: Dispatcher,
    process: Process,
    set_parameter: SetParameter,
    get_parameter: GetParameter,
    num_programs: i32,
    num_params: i32,
    num_inputs: i32,
    num_outputs: i32,
    flags: i32,
    resvd1: isize,
    resvd2: isize,
    initial_delay: i32,
    real_qualities: i32,
    off_qualities: i32,
    io_ratio: f32,
    object: *mut c_void,
    user: *mut c_void,
    unique_id: i32,
    version: i32,
    process_replacing: Process,
    process_double_replacing: ProcessDouble,
    future: [u8; 56],
}

/// `effect` must stay the first field: the host hands back `*mut AEffect`
/// and we cast it to `*mut Plugin`.
#[repr(C)]
struct Plugin {
    effect: AEffect,
    gain_param: f32,
    comp_param: f32,
    punch_param: f32,
    dir_param: f32,
    comp: Compressor,
    punch: Punch,
    dir: Dir,
    limiter: Limiter,
}

/// Feed-forward peak compressor, all channels linked.
struct Compressor {
    env_db: f32,
    attack: f32,
    release: f32,
}

impl Compressor {
    fn new(sample_rate: f32) -> Self {
        let mut c = Compressor { env_db: -120.0, attack: 0.0, release: 0.0 };
        c.configure(sample_rate);
        c
    }

    fn configure(&mut self, sample_rate: f32) {
        let sr = if sample_rate.is_finite() && sample_rate >= 8000.0 { sample_rate } else { 48000.0 };
        self.attack = 1.0 - (-1.0 / (COMP_ATTACK_S * sr)).exp();
        self.release = 1.0 - (-1.0 / (COMP_RELEASE_S * sr)).exp();
        self.env_db = -120.0;
    }

    /// Static curve: gain change in dB for a level in dB, soft knee.
    fn curve_db(level_db: f32, amount: f32) -> f32 {
        let ratio = 1.0 + COMP_MAX_RATIO_EXTRA * amount;
        let slope = 1.0 - 1.0 / ratio;
        let over = level_db - COMP_THRESHOLD_DB;
        let half = COMP_KNEE_DB / 2.0;
        let reduction = if over <= -half {
            0.0
        } else if over >= half {
            slope * over
        } else {
            slope * (over + half) * (over + half) / (2.0 * COMP_KNEE_DB)
        };
        amount * COMP_MAX_MAKEUP_DB - reduction
    }

    #[inline]
    fn tick(&mut self, frame: &mut [f32; CHANNELS], amount: f32) {
        if amount <= 0.0 {
            return;
        }
        let mut peak = 0.0f32;
        for &s in frame.iter() {
            peak = peak.max(s.abs());
        }
        let level_db = if peak > 1e-6 { 20.0 * peak.log10() } else { -120.0 };
        let coeff = if level_db > self.env_db { self.attack } else { self.release };
        self.env_db += (level_db - self.env_db) * coeff;
        let g = 10f32.powf(Self::curve_db(self.env_db, amount) / 20.0);
        for s in frame.iter_mut() {
            *s *= g;
        }
    }
}

struct Limiter {
    sample_rate: f32,
    look: usize,      // look-ahead length in samples
    pos: usize,       // ring position for delay and boxbuf (length look)
    hpos: usize,      // ring position for hold (length look + 1)
    clipped: u64,     // times the last-resort guard had to act
    delay: Vec<[f32; CHANNELS]>,
    hold: Vec<f32>,   // required gain history for the window minimum
    boxbuf: Vec<f32>, // smoothed gain history for the moving average
    box_sum: f64,
    env: f32,
    release: f32,
}

impl Limiter {
    fn new(sample_rate: f32) -> Self {
        let mut l = Limiter {
            sample_rate,
            look: 1,
            pos: 0,
            hpos: 0,
            clipped: 0,
            delay: vec![[0.0; CHANNELS]; MAX_LOOKAHEAD],
            hold: vec![1.0; MAX_LOOKAHEAD + 1],
            boxbuf: vec![1.0; MAX_LOOKAHEAD],
            box_sum: 0.0,
            env: 1.0,
            release: 0.0,
        };
        l.configure(sample_rate);
        l
    }

    fn configure(&mut self, sample_rate: f32) {
        let sr = if sample_rate.is_finite() && sample_rate >= 8000.0 { sample_rate } else { 48000.0 };
        self.sample_rate = sr;
        self.look = ((sr * LOOKAHEAD_S) as usize).clamp(1, MAX_LOOKAHEAD);
        self.release = 1.0 - (-1.0 / (RELEASE_S * sr)).exp();
        self.reset();
    }

    fn reset(&mut self) {
        self.pos = 0;
        self.hpos = 0;
        for d in self.delay.iter_mut() {
            *d = [0.0; CHANNELS];
        }
        for h in self.hold.iter_mut() {
            *h = 1.0;
        }
        for b in self.boxbuf.iter_mut() {
            *b = 1.0;
        }
        self.box_sum = self.look as f64;
        self.env = 1.0;
    }

    /// Processes one frame in place. `frame` holds the already boosted samples.
    ///
    /// Peak hold over `look` samples, then a release envelope, then a moving
    /// average over the same `look` samples. A peak's gain is held for the whole
    /// averaging window, so by the time that peak leaves the delay line the
    /// gain applied to it is at or below what it needs.
    #[inline]
    fn tick(&mut self, frame: &mut [f32; CHANNELS]) {
        let mut peak = 0.0f32;
        for &s in frame.iter() {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        }
        let need = if peak > CEILING { CEILING / peak } else { 1.0 };

        let n = self.look;
        let p = self.pos;
        // The hold window is one longer than the delay and the average, so the
        // average that lands on a delayed peak only contains held values that
        // already saw that peak.
        self.hold[self.hpos] = need;
        self.hpos = if self.hpos >= n { 0 } else { self.hpos + 1 };
        let mut held = 1.0f32;
        for &h in &self.hold[..=n] {
            if h < held {
                held = h;
            }
        }

        // Release: rise slowly toward 1, drop instantly to the held minimum.
        self.env += (1.0 - self.env) * self.release;
        if held < self.env {
            self.env = held;
        }

        self.box_sum += self.env as f64 - self.boxbuf[p] as f64;
        self.boxbuf[p] = self.env;
        let gain = (self.box_sum / n as f64) as f32;

        let out = self.delay[p];
        self.delay[p] = *frame;
        self.pos = if p + 1 >= n { 0 } else { p + 1 };
        if self.pos == 0 {
            // Re-sum once per window so float error can't build up.
            self.box_sum = self.boxbuf[..n].iter().map(|&v| v as f64).sum();
        }

        for (o, &d) in frame.iter_mut().zip(out.iter()) {
            let v = d * gain;
            // Last-resort guard. With the math above it should never engage.
            if v.abs() > CEILING * 1.0001 {
                self.clipped += 1;
            }
            *o = if v.is_finite() { v.clamp(-CEILING, CEILING) } else { 0.0 };
        }
    }
}

fn gain_linear(param: f32) -> f32 {
    let db = param.clamp(0.0, 1.0) * MAX_GAIN_DB;
    10f32.powf(db / 20.0)
}

unsafe fn plugin<'a>(effect: *mut AEffect) -> Option<&'a mut Plugin> {
    if effect.is_null() {
        None
    } else {
        Some(&mut *(effect as *mut Plugin))
    }
}

unsafe fn write_str(ptr: *mut c_void, max: usize, s: &str) {
    if ptr.is_null() {
        return;
    }
    let dst = ptr as *mut u8;
    let bytes = s.as_bytes();
    let len = bytes.len().min(max - 1);
    ptr::copy_nonoverlapping(bytes.as_ptr(), dst, len);
    *dst.add(len) = 0;
}

extern "C" fn dispatcher(effect: *mut AEffect, opcode: i32, index: i32, _value: isize, ptr: *mut c_void, opt: f32) -> isize {
    unsafe {
        let Some(p) = plugin(effect) else { return 0 };
        match opcode {
            EFF_OPEN => 0,
            EFF_CLOSE => {
                drop(Box::from_raw(effect as *mut Plugin));
                1
            }
            EFF_SET_SAMPLE_RATE => {
                p.comp.configure(opt);
                p.punch.configure(opt);
                p.dir.configure(opt);
                p.limiter.configure(opt);
                p.effect.initial_delay = p.limiter.look as i32;
                0
            }
            EFF_MAINS_CHANGED => {
                p.comp.env_db = -120.0;
                let sr = p.limiter.sample_rate;
                p.punch.configure(sr);
                p.dir.configure(sr);
                p.limiter.reset();
                0
            }
            EFF_GET_PARAM_NAME if (0..PARAMS.len() as i32).contains(&index) => {
                write_str(ptr, 8, PARAMS[index as usize]);
                0
            }
            EFF_GET_PARAM_LABEL if (0..PARAMS.len() as i32).contains(&index) => {
                write_str(ptr, 8, if index == 0 { "dB" } else { "%" });
                0
            }
            EFF_GET_PARAM_DISPLAY if index == 0 => {
                write_str(ptr, 8, &format!("{:.1}", p.gain_param.clamp(0.0, 1.0) * MAX_GAIN_DB));
                0
            }
            EFF_GET_PARAM_DISPLAY if (1..PARAMS.len() as i32).contains(&index) => {
                let v = [p.comp_param, p.punch_param, p.dir_param][index as usize - 1];
                write_str(ptr, 8, &format!("{:.0}", v * 100.0));
                0
            }
            EFF_CAN_BE_AUTOMATED => 1,
            EFF_GET_EFFECT_NAME => {
                write_str(ptr, 32, "Volume Boost");
                1
            }
            EFF_GET_PRODUCT_STRING => {
                write_str(ptr, 64, "Volume Boost Limiter");
                1
            }
            EFF_GET_VENDOR_STRING => {
                write_str(ptr, 64, "udaysinh");
                1
            }
            EFF_GET_VENDOR_VERSION => 1000,
            EFF_GET_VST_VERSION => 2400,
            _ => 0,
        }
    }
}

extern "C" fn set_parameter(effect: *mut AEffect, index: i32, value: f32) {
    unsafe {
        if let Some(p) = plugin(effect) {
            if value.is_finite() {
                match index {
                    0 => p.gain_param = value.clamp(0.0, 1.0),
                    1 => p.comp_param = value.clamp(0.0, 1.0),
                    2 => p.punch_param = value.clamp(0.0, 1.0),
                    3 => p.dir_param = value.clamp(0.0, 1.0),
                    _ => {}
                }
            }
        }
    }
}

extern "C" fn get_parameter(effect: *mut AEffect, index: i32) -> f32 {
    unsafe {
        match plugin(effect) {
            Some(p) if index == 0 => p.gain_param,
            Some(p) if index == 1 => p.comp_param,
            Some(p) if index == 2 => p.punch_param,
            Some(p) if index == 3 => p.dir_param,
            _ => 0.0,
        }
    }
}

extern "C" fn process_replacing(effect: *mut AEffect, inputs: *mut *mut f32, outputs: *mut *mut f32, frames: i32) {
    unsafe {
        let Some(p) = plugin(effect) else { return };
        if inputs.is_null() || outputs.is_null() || frames <= 0 {
            return;
        }
        let gain = gain_linear(p.gain_param);
        let amount = p.comp_param;
        let (punch, dir) = (p.punch_param, p.dir_param);
        let mut ins = [ptr::null_mut::<f32>(); CHANNELS];
        let mut outs = [ptr::null_mut::<f32>(); CHANNELS];
        for c in 0..CHANNELS {
            ins[c] = *inputs.add(c);
            outs[c] = *outputs.add(c);
        }
        for i in 0..frames as usize {
            let mut frame = [0.0f32; CHANNELS];
            for c in 0..CHANNELS {
                if !ins[c].is_null() {
                    frame[c] = *ins[c].add(i) * gain;
                }
            }
            p.comp.tick(&mut frame, amount);
            p.punch.tick(&mut frame, punch);
            p.dir.tick(&mut frame, dir);
            p.limiter.tick(&mut frame);
            for c in 0..CHANNELS {
                if !outs[c].is_null() {
                    *outs[c].add(i) = frame[c];
                }
            }
        }
    }
}

extern "C" fn process_double(_: *mut AEffect, _: *mut *mut f64, _: *mut *mut f64, _: i32) {}

/// VST 2.x entry point looked up by Equalizer APO.
#[no_mangle]
pub extern "C" fn VSTPluginMain(_host: HostCallback) -> *mut AEffect {
    let plugin = Box::new(Plugin {
        effect: AEffect {
            magic: MAGIC,
            dispatcher,
            process: process_replacing,
            set_parameter,
            get_parameter,
            num_programs: 0,
            num_params: PARAMS.len() as i32,
            num_inputs: CHANNELS as i32,
            num_outputs: CHANNELS as i32,
            flags: FLAG_CAN_REPLACING,
            resvd1: 0,
            resvd2: 0,
            initial_delay: 0,
            real_qualities: 0,
            off_qualities: 0,
            io_ratio: 1.0,
            object: ptr::null_mut(),
            user: ptr::null_mut(),
            unique_id: i32::from_be_bytes(*b"VbLm"),
            version: 1000,
            process_replacing,
            process_double_replacing: process_double,
            future: [0; 56],
        },
        gain_param: 0.0,
        comp_param: 0.0,
        punch_param: 0.0,
        dir_param: 0.0,
        comp: Compressor::new(48000.0),
        punch: Punch::new(48000.0),
        dir: Dir::new(48000.0),
        limiter: Limiter::new(48000.0),
    });
    let raw = Box::into_raw(plugin);
    unsafe {
        (*raw).effect.object = raw as *mut c_void;
        (*raw).effect.initial_delay = (*raw).limiter.look as i32;
    }
    raw as *mut AEffect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_exceeds_ceiling() {
        let mut l = Limiter::new(48000.0);
        let g = gain_linear(1.0);
        let mut worst = 0.0f32;
        for i in 0..48000 {
            let t = i as f32 / 48000.0;
            let s = (t * 440.0 * std::f32::consts::TAU).sin() * if i % 9000 < 40 { 1.0 } else { 0.5 };
            let mut f = [s * g; CHANNELS];
            f[1] = -s * g;
            l.tick(&mut f);
            for v in f {
                worst = worst.max(v.abs());
            }
        }
        assert!(worst <= CEILING + 1e-6, "peak {worst}");
        assert_eq!(l.clipped, 0, "guard had to clip");
    }

    #[test]
    fn quiet_audio_passes_with_gain() {
        let mut l = Limiter::new(48000.0);
        let g = gain_linear(0.5); // +6 dB
        let mut last = 0.0;
        for _ in 0..1000 {
            let mut f = [0.1 * g; CHANNELS];
            l.tick(&mut f);
            last = f[0];
        }
        assert!((last - 0.1 * g).abs() < 1e-4, "got {last}");
    }

    #[test]
    fn compressor_lifts_quiet_and_tames_loud() {
        // amount 1: quiet stays near +10 dB makeup, loud gets pulled down.
        let quiet = Compressor::curve_db(-50.0, 1.0);
        let loud = Compressor::curve_db(-3.0, 1.0);
        assert!((quiet - 10.0).abs() < 1e-3, "{quiet}");
        assert!(loud < -2.0, "{loud}"); // -3 dBFS in: 12.75 dB reduction, 10 dB makeup
        assert_eq!(Compressor::curve_db(-3.0, 0.0), 0.0);
    }

    #[test]
    fn dir_widens_level_difference_and_keeps_lows() {
        let sr = 48000.0;
        let mut d = Dir::new(sr);
        let (mut il, mut ir, mut ol, mut or) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for i in 0..48000 {
            let t = i as f32 / sr;
            let s = (t * 4000.0 * std::f32::consts::TAU).sin();
            let mut f = [0.0f32; CHANNELS];
            f[0] = s * 0.5; // source on the left: left louder
            f[1] = s * 0.25;
            if i > 4800 {
                il += (f[0] * f[0]) as f64;
                ir += (f[1] * f[1]) as f64;
            }
            d.tick(&mut f, 0.8);
            if i > 4800 {
                ol += (f[0] * f[0]) as f64;
                or += (f[1] * f[1]) as f64;
            }
        }
        let before = 10.0 * (il / ir).log10();
        let after = 10.0 * (ol / or).log10();
        assert!(after > before + 3.0, "{before} -> {after}");

        // A centred low tone stays as it was.
        let mut d = Dir::new(sr);
        let mut worst = 0.0f32;
        for i in 0..48000 {
            let s = (i as f32 / sr * 60.0 * std::f32::consts::TAU).sin() * 0.5;
            let mut f = [0.0f32; CHANNELS];
            f[0] = s;
            f[1] = s;
            d.tick(&mut f, 1.0);
            if i > 4800 {
                worst = worst.max((f[0] - f[1]).abs());
            }
        }
        assert!(worst < 1e-4, "{worst}");
    }

    #[test]
    fn punch_lifts_attacks_only() {
        let mut p = Punch::new(48000.0);
        let mut first = 0.0f32;
        let mut late = 0.0f32;
        for i in 0..9600 {
            let mut f = [if i < 9600 { 0.3 } else { 0.0 }; CHANNELS];
            p.tick(&mut f, 1.0);
            if i == 48 {
                first = f[0];
            }
            if i == 9000 {
                late = f[0];
            }
        }
        assert!(first > 0.45, "attack {first}");
        assert!((late - 0.3).abs() < 0.01, "sustain {late}");
    }

    #[test]
    fn plugin_roundtrip() {
        extern "C" fn host(_: *mut AEffect, _: i32, _: i32, _: isize, _: *mut c_void, _: f32) -> isize {
            0
        }
        let e = VSTPluginMain(host);
        unsafe {
            assert_eq!((*e).magic, MAGIC);
            let mut name = [0u8; 64];
            ((*e).dispatcher)(e, EFF_GET_PARAM_NAME, 0, 0, name.as_mut_ptr() as *mut c_void, 0.0);
            assert_eq!(&name[..5], b"Gain\0");
            ((*e).set_parameter)(e, 0, 0.75);
            ((*e).set_parameter)(e, 1, 0.6);
            let mut comp = [0u8; 64];
            ((*e).dispatcher)(e, EFF_GET_PARAM_NAME, 1, 0, comp.as_mut_ptr() as *mut c_void, 0.0);
            assert_eq!(&comp[..5], b"Comp\0");
            assert!((((*e).get_parameter)(e, 1) - 0.6).abs() < 1e-6);
            ((*e).dispatcher)(e, EFF_SET_SAMPLE_RATE, 0, 0, ptr::null_mut(), 44100.0);
            ((*e).dispatcher)(e, EFF_MAINS_CHANGED, 0, 1, ptr::null_mut(), 0.0);
            let mut bufs = vec![vec![0.9f32; 256]; CHANNELS];
            let mut ptrs: Vec<*mut f32> = bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
            ((*e).process_replacing)(e, ptrs.as_mut_ptr(), ptrs.as_mut_ptr(), 256);
            for b in &bufs {
                for &v in b {
                    assert!(v.abs() <= CEILING + 1e-6);
                }
            }
            ((*e).dispatcher)(e, EFF_CLOSE, 0, 0, ptr::null_mut(), 0.0);
        }
    }
}
