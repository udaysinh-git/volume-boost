import numpy as np, soundfile as sf
from scipy.signal import lfilter, find_peaks
sr=48000
def onepole(x,fc):
    a=np.exp(-2*np.pi*fc/sr); return lfilter([1-a],[1,-a],x)
def width(L,R,w,fc=800):
    M=(L+R)/2; S=(L-R)/2; Sh=S-onepole(S,fc); S2=S+w*Sh; return M+S2, M-S2
def env(x,att,rel):
    a=np.exp(-1/(att*sr)); r=np.exp(-1/(rel*sr)); e=np.zeros_like(x); v=0.0
    for i,s in enumerate(x):
        c=a if s>v else r; v=c*v+(1-c)*s; e[i]=v
    return e
def punch(L,R,p,maxdb=8):
    pk=np.maximum(abs(L),abs(R))
    f=env(pk,0.001,0.04); s=env(pk,0.025,0.04)
    gdb=np.clip(20*np.log10((f+1e-6)/(s+1e-6)),0,None)*p; gdb=np.minimum(gdb,maxdb*p)
    g=10**(gdb/20); return L*g,R*g
def onsets(L,R):
    e=L**2+R**2; n=480; fr=np.array([e[i:i+n].sum() for i in range(0,len(e)-n,n)]); db=10*np.log10(fr+1e-12)
    rise=db[3:]-db[:-3]; pk,_=find_peaks(rise,height=10,distance=4); return (pk+3)*n
def metrics(L,R,idx):
    ild=[];crest=[]
    for i in idx:
        l=L[i:i+2400]; r=R[i:i+2400]
        if len(l)<2400: continue
        el,er=np.sqrt((l**2).mean()+1e-12),np.sqrt((r**2).mean()+1e-12); ild.append(abs(20*np.log10(el/er)))
        seg=np.maximum(abs(l),abs(r)); crest.append(20*np.log10(seg[:480].max()/(np.sqrt((L[i-4800:i]**2).mean())+1e-9)))
    return np.median(ild), np.median(crest)
for f in ['5UUDlM7a45k.wav','BMqDCws-C8o.wav']:
    x,_=sf.read(f); x=x[:sr*60]; L,R=x[:,0],x[:,1]; idx=onsets(L,R)
    base=metrics(L,R,idx)
    print(f, 'steps', len(idx))
    for w,p in [(0,0),(0.5,0),(1.0,0),(0,0.5),(0.5,0.5),(0.75,0.6)]:
        l,r=width(L,R,w); l,r=punch(l,r,p); m=metrics(l,r,idx)
        print(f'  width {w:.2f} punch {p:.1f}: left/right difference {m[0]:.1f} dB (was {base[0]:.1f}), step stands out {m[1]:.1f} dB (was {base[1]:.1f})')
