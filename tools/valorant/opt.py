import numpy as np, itertools
exec(open('analyze.py').read().split("rows = {}")[0])
from scipy.signal import freqz
sr=48000
def peq(f,g,q):
    A=10**(g/40); w=2*np.pi*f/sr; al=np.sin(w)/(2*q); return [1+al*A,-2*np.cos(w),1-al*A],[1+al/A,-2*np.cos(w),1-al/A]
def hp(f,q):
    w=2*np.pi*f/sr; al=np.sin(w)/(2*q); c=np.cos(w); return [(1+c)/2,-(1+c),(1+c)/2],[1+al,-2*c,1-al]
def hs(f,g,q):
    A=10**(g/40); w=2*np.pi*f/sr; c=np.cos(w); al=np.sin(w)/(2*q); s=2*np.sqrt(A)*al
    return [A*((A+1)+(A-1)*c+s),-2*A*((A-1)+(A+1)*c),A*((A+1)+(A-1)*c-s)],[(A+1)-(A-1)*c+s,2*((A-1)-(A+1)*c),(A+1)-(A-1)*c-s]
def ls(f,g,q): 
    b,a=hs(f,-g,q); # low shelf = inverse-ish: use proper formula
    A=10**(g/40); w=2*np.pi*f/sr; c=np.cos(w); al=np.sin(w)/(2*q); s=2*np.sqrt(A)*al
    return [A*((A+1)-(A-1)*c+s),2*A*((A-1)-(A+1)*c),A*((A+1)-(A-1)*c-s)],[(A+1)+(A-1)*c+s,-2*((A-1)+(A+1)*c),(A+1)+(A-1)*c-s]
bs=np.array([b for b in bands if b!=80], dtype=float)
def resp(curve):
    out=[]
    for f in bs:
        H=1
        for b,a in curve: H*=freqz(b,a,[f],fs=sr)[1][0]
        out.append(20*np.log10(abs(H)))
    return np.array(out)
def aw(f):
    f2=f*f; r=(12194**2*f2*f2)/((f2+20.6**2)*np.sqrt((f2+107.7**2)*(f2+737.9**2))*(f2+12194**2)); return 20*np.log10(r)+2.0
A=aw(bs)
def spec(p,m):
    s,_=third_oct(p,m); return np.array([v for b,v in zip(bands,s) if b!=80])
steps=[spec(p,'onsets') for p in ['NNBI1oUITZQ.wav','5UUDlM7a45k.wav','BMqDCws-C8o.wav']]
ab=spec('P9se-iptmqc.wav','loud')
tot=lambda s,g: 10*np.log10(np.sum(10**((s+g+A)/10)))
def score(g): return np.mean([tot(s,g)-tot(s,0) for s in steps])-(tot(ab,g)-tot(ab,0))
best=[]
for lsg, pf, pg, pq, mg, hg in itertools.product([0,-2,-4],[315,380,450],[2,3,4,5],[0.8,1.1,1.5],[0,-1.5,-3],[0,1.5,3]):
    c=[hp(45,.71)]+([ls(90,lsg,.71)] if lsg else [])+[peq(pf,pg,pq)]+([peq(1600,mg,.8)] if mg else [])+([peq(6500,hg,1.2)] if hg else [])+[hs(12000,-2,.71)]
    r=resp(c)
    if r.max()>5 or r.min()<-5.5: continue
    best.append((score(r),lsg,pf,pg,pq,mg,hg,r))
best.sort(key=lambda t:-t[0])
for b in best[:6]: print(f'{b[0]:+.2f} dB  lowshelf90 {b[1]}  peak {b[2]}Hz {b[3]:+}dB Q{b[4]}  mid1600 {b[5]}  click6500 {b[6]:+}')
b=best[0]; print('response:', ' '.join(f'{int(f)}:{v:+.1f}' for f,v in zip(bs,b[7])))
