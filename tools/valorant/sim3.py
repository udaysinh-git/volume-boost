import numpy as np, soundfile as sf
exec(open("sim2.py").read().split("\nfor f in")[0])
def hi_ild(L,R,idx):
    Lh=L-onepole(L,1000); Rh=R-onepole(R,1000); v=[]
    for i in idx:
        l=Lh[i:i+2400]; r=Rh[i:i+2400]
        v.append(abs(10*np.log10(((l**2).mean()+1e-12)/((r**2).mean()+1e-12))))
    return np.median(v)
for f in ['5UUDlM7a45k.wav','BMqDCws-C8o.wav']:
    x,_=sf.read(f); x=x[:sr*60]; L,R=x[:,0],x[:,1]; idx=[i for i in onsets(L,R) if i>4800]
    print(f, f'original: highs L/R difference {hi_ild(L,R,idx):.1f} dB, overall {metrics(L,R,idx)[0]:.1f} dB')
    for k,mx in [(0.8,6),(1.2,8),(1.5,8),(2.0,10)]:
        l,r=ild_expand(L,R,k,maxdb=mx)
        print(f'  strength {k}: highs {hi_ild(l,r,idx):.1f} dB, overall {metrics(l,r,idx)[0]:.1f} dB')
