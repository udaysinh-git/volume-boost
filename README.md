# Volume Boost

Windows tray app that turns audio up past 100%, to a maximum of 400% (+12 dB), and adds sound modes for games, calls, movies and music. Written in Rust.

Windows can't push volume above 100% from a normal app, so the audio work happens inside [Equalizer APO](https://sourceforge.net/projects/equalizerapo/), which sits in the Windows audio engine. The app writes one config file for it, and that file loads `boost_limiter.dll`, a VST2 plugin from this repo.

## Signal chain

```
app audio -> mode EQ (Equalizer APO filters) -> boost_limiter.dll -> output device
                                                gain -> compressor -> punch -> dir -> limiter
```

- Gain: 0 to +12 dB, from the slider.
- Compressor: linked across channels, -20 dB threshold, up to 4:1, up to +10 dB makeup. Raises quiet sounds and holds loud ones down.
- Punch: lifts the attack of short sounds by up to 10 dB, using a fast and a slow envelope.
- Dir: widens the left/right level difference above 1 kHz (1.0 doubles it, capped at 10 dB). It changes levels only, never the timing between the ears, so a game's HRTF cues survive.
- Limiter: 2 ms look-ahead, -1 dBFS ceiling. Nothing leaves the plugin louder than that.

Standard mode at 100% writes an empty config, so nothing is processed at all.

## Modes

| Mode | Key | EQ | Comp | Punch | Dir |
| --- | --- | --- | --- | --- | --- |
| Standard | 1 | none | 0 | 0 | 0 |
| Game | 2 | high-pass 45 Hz, +2.5 dB at 350 Hz, +2.5 dB at 3.5 kHz, +2 dB at 6.5 kHz, -2 dB shelf from 12 kHz | 0.40 | 0.80 | 0.75 |
| Voice | 3 | high-pass 90 Hz, -2 dB at 300 Hz, +4 dB at 2.5 kHz, -2 dB shelf from 9 kHz | 0.80 | 0 | 0 |
| Movie | 4 | +2 dB shelf below 80 Hz, +3 dB at 2.2 kHz | 0.70 | 0 | 0.25 |
| Music | 5 | +3.5 dB shelf below 105 Hz, +2.5 dB shelf from 10 kHz | 0.15 | 0 | 0 |

A mode keeps working at 100%: its EQ and dynamics still apply, only the extra gain is zero. The modes are defined in `MODES` in `app/src/main.rs`.

### Game mode and Valorant

Game mode is tuned on Valorant footstep recordings. The scripts are in `tools/valorant/`:

- `analyze.py` compares third-octave spectra of footstep onsets with ability sounds. Footsteps carry their energy at 100 to 500 Hz and are about 8 dB stronger than ability sounds at 300 to 500 Hz. Some surfaces add a click at 6 to 8 kHz.
- `opt.py` searches EQ curves for the most footstep separation. EQ alone tops out around +1.7 dB, so direction and clarity come from Punch and Dir instead.
- `sim.py`, `sim2.py` and `sim3.py` simulate the stages on directional footstep clips. Plain mid/side widening reduced the left/right difference (4.0 to 2.4 dB on one clip), because HRTF audio encodes direction partly as timing. That is why Dir works on levels only.

Measured through Equalizer APO on a directional clip, Game mode took the left/right difference of footstep highs from 8.5 to 13.9 dB and raised steps 3.7 dB over the background, at about 1% of one CPU core.

Compression stays moderate in Game mode because Valorant uses footstep loudness to tell distance. In the game, keep HRTF on and Windows Sonic, Dolby Atmos or any other spatial sound off, since they fight the game's HRTF.

## Use

- Left-click the tray icon for the popup. Drag the slider, scroll over it, or use the arrow keys. Home sets 100%, End sets 400%.
- The icon row under the slider picks the mode. Hover for a tooltip, or press 1 to 5 while the popup is open.
- Right-click the tray icon for level presets, modes, Start with Windows, Choose devices (Equalizer APO's Device Selector) and Quit.
- Quit turns everything off (100%, Standard). The level and mode are saved and come back on the next start.
- The app starts with Windows by default. Turn that off in the tray menu or in Task Manager under Startup apps.

## Install

1. Install Equalizer APO: `choco install equalizerapo`.
2. Run Equalizer APO's `DeviceSelector.exe` as admin, tick every output you want boosted and reboot. Start it from its own folder (`C:\Program Files\EqualizerAPO`): it loads its Qt files relative to the working directory and otherwise fails with "Qt platform plugin could not be initialized". The tray menu's Choose devices item does this for you.
3. Download the `volume-boost` artifact from the latest `build` run and run `install.ps1` from that folder. It asks for admin once to copy the plugin into `C:\Program Files\EqualizerAPO\VSTPlugins`, makes the config folder writable, adds `Include: boost.txt` to `config.txt`, then installs the app to `%LOCALAPPDATA%\Programs\VolumeBoost` and starts it.

Equalizer APO's own default `config.txt` has a -6 dB preamp. Replace it with just `Include: boost.txt` or everything will be quieter than expected.

## Files and settings

| What | Where |
| --- | --- |
| App | `%LOCALAPPDATA%\Programs\VolumeBoost\VolumeBoost.exe` |
| Plugin | `C:\Program Files\EqualizerAPO\VSTPlugins\boost_limiter.dll` |
| Config the app writes | `C:\Program Files\EqualizerAPO\config\boost.txt` |
| Level and mode | `HKCU\Software\VolumeBoost`, values `Percent` and `Mode` |
| Startup entry | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `Volume Boost` |

Equalizer APO watches its config folder, so a new `boost.txt` takes effect within a moment, without restarting anything.

## Troubleshooting

- No change in sound: Equalizer APO is probably not enabled on that output. Open Choose devices, tick the device, reboot.
- An app goes silent after Device Selector or `install.ps1`: both can restart the Windows audio service, and apps that were playing don't always reconnect. Reopen the app.
- Device Selector reports "Check failed" and switches a device to SFX/MFX: this happens on outputs that already have vendor effects (Nahimic on the Realtek speakers here). The fallback works; let it finish.
- Nahimic only processes the outputs it is installed on. It doesn't touch USB headsets, so it doesn't interfere with Game mode there. On speakers, turn off its surround effect when playing a game with HRTF.
- A warning line at the bottom of the popup means `boost.txt` couldn't be written or the plugin is missing. Rerun `install.ps1`.
- Replacing the plugin while audio is playing can fail because `audiodg.exe` holds the DLL. `install.ps1` restarts the audio service and tries again.

### The boost stops on one device

Other audio software can rewrite a device's effect slots and drop Equalizer APO. Nahimic did this to a USB headset here. The guard in `tools/apo-guard` fixes it: it watches the audio device settings in the registry, puts Equalizer APO back on the devices you chose in Device Selector, and restarts the audio service so the change applies.

Install it with `powershell -ExecutionPolicy Bypass -File tools\apo-guard\install-guard.ps1`. It builds `ApoGuard.exe` with the C# compiler that ships with Windows, copies it to `C:\Program Files\VolumeBoost` and registers an elevated logon task named "Volume Boost APO Guard". It stops after 3 repairs in 10 minutes so two programs cannot fight forever. The log is `C:\ProgramData\VolumeBoost\apo-guard.log`.

## Testing without a device

Equalizer APO's `Benchmark.exe` runs the current config over a file:

```
"C:\Program Files\EqualizerAPO\Benchmark.exe" -i in.wav -o out.wav --nopause
```

Point `VSTPlugin: Library` in `boost.txt` at an absolute path to test a new DLL before installing it. Unit tests cover the limiter ceiling, compressor curve, Punch, Dir and the config text: `cargo test --release`.

## Build

Builds run on GitHub Actions (`build` workflow, started by hand). It runs the tests, builds both crates in release mode with a static CRT (the plugin loads inside `audiodg.exe` and must not depend on a VC++ runtime) and uploads `VolumeBoost.exe`, `boost_limiter.dll` and `install.ps1` as the `volume-boost` artifact.

## Layout

- `app/`: the tray app. Win32 through `windows-sys`, Lucide icons embedded as resources, per-monitor DPI aware.
- `limiter/`: the VST2 plugin, written against the raw VST 2.4 ABI with no dependencies. 8 linked channels. Parameters: `Gain`, `Comp`, `Punch`, `Dir`, all 0 to 1.
- `tools/make_icons.py`: draws the tray icons and packs the mode icons. `tools/render_mode_icons.js` renders the Lucide icons it packs.
- `tools/valorant/`: the footstep analysis behind Game mode.
- `install.ps1`: installer.

Mode icons are from [Lucide](https://lucide.dev) (ISC license).
