import numpy as np, soundfile as sf
exec(open('sim.py').read().split("for f in")[0].replace("np.sqrt((L[i-4800:i]**2).mean())","np.sqrt((L[max(0,i-4800):i+1]**2).mean())"))
def ild_expand(L,R,k,fc=1000,maxdb=6):
    Ll=onepole(L,fc); Rl=onepole(R,fc); Lh=L-Ll; Rh=R-Rl
    eL=env(abs(Lh),0.005,0.06); eR=env(abs(Rh),0.005,0.06)
    d=np.clip(20*np.log10((eL+1e-7)/(eR+1e-7)),-30,30)   # current difference in dB
    g=np.clip(d*k/2,-maxdb,maxdb)                         # push each side half of k*d further apart
    return Ll+Lh*10**(g/20), Rl+Rh*10**(-g/20)
for f in ['5UUDlM7a45k.wav','BMqDCws-C8o.wav']:
    x,_=sf.read(f); x=x[:sr*60]; L,R=x[:,0],x[:,1]; idx=[i for i in onsets(L,R) if i>4800]
    base=metrics(L,R,idx); print(f, 'steps', len(idx))
    for k,p in [(0.5,0),(1.0,0),(0,1.0),(0.6,0.7),(0.8,1.0)]:
        l,r=ild_expand(L,R,k) if k else (L,R); l,r=punch(l,r,p,maxdb=10) if p else (l,r); m=metrics(l,r,idx)
        print(f'  dir {k:.1f} punch {p:.1f}: L/R difference {m[0]:.1f} dB (was {base[0]:.1f}), step over background {m[1]:.1f} dB (was {base[1]:.1f})')
