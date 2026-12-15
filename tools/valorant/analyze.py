import sys, numpy as np, soundfile as sf
from scipy.signal import stft, find_peaks
bands = [63,80,100,125,160,200,250,315,400,500,630,800,1000,1250,1600,2000,2500,3150,4000,5000,6300,8000,10000,12500,16000]
def third_oct(path, mode):
    x, sr = sf.read(path); x = x.mean(1) if x.ndim > 1 else x
    f, t, Z = stft(x, sr, nperseg=2048, noverlap=1536); P = np.abs(Z)**2
    e = P.sum(0); edb = 10*np.log10(e+1e-12)
    if mode == 'onsets':
        # transient frames: energy jump vs 120 ms before, the footstep hits
        lag = 12
        rise = edb[lag:] - edb[:-lag]
        pk, _ = find_peaks(rise, height=10, distance=8)
        sel = pk + lag
    else:
        sel = np.where(edb > np.percentile(edb, 50))[0]
    S = P[:, sel].mean(1)
    out = []
    for c in bands:
        lo, hi = c/2**(1/6), c*2**(1/6)
        m = (f >= lo) & (f < hi)
        out.append(10*np.log10(S[m].sum()+1e-15))
    out = np.array(out); return out - out.max(), len(sel)
rows = {}
for name, path, mode in [('steps_agents','NNBI1oUITZQ.wav','onsets'),('steps_dir1','5UUDlM7a45k.wav','onsets'),('steps_dir2','BMqDCws-C8o.wav','onsets'),('abilities','P9se-iptmqc.wav','loud')]:
    rows[name], n = third_oct(path, mode); print(name, 'frames', n)
print('Hz     ' + ' '.join(f'{n[:9]:>10}' for n in rows))
for i, c in enumerate(bands):
    print(f'{c:>6} ' + ' '.join(f'{rows[n][i]:>10.1f}' for n in rows))
steps = np.mean([rows['steps_agents'], rows['steps_dir1'], rows['steps_dir2']], 0)
diff = steps - rows['abilities']
print('\nfootsteps minus abilities (relative, dB): where steps stand out')
for c, d in zip(bands, diff - diff.mean()): print(f'{c:>6} {d:+6.1f} ' + '#'*max(0,int(d+6)))
