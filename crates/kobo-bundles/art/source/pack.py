"""Packs a master and its tints into one small PNG: ink, paper, then the tints."""
import sys, zlib, struct
from tint import *
def png(ink,out,path):
    used=sorted(set(np.unique(out))-{0}); m=np.zeros(256,'uint8'); m[0]=1
    for i,k in enumerate(used): m[k]=2+i
    px=m[out]; px[ink]=0; pal=[(0,0,0),(255,255,255)]+[INK[KEYS[k]] for k in used]
    # A patch of tint too thin to see costs more than it shows.
    depth=2 if len(pal)<=4 else 4; per=8//depth; h,w=px.shape
    p=np.pad(px,((0,0),(0,-w%per))); row=np.zeros((h,p.shape[1]//per),'uint8')
    for i in range(per): row|=(p[:,i::per]<<(8-depth*(i+1))).astype('uint8')
    best=None
    for f in (0,2):
        r=row.copy()
        if f==2: r[1:]=row[1:]-row[:-1]
        raw=b''.join(bytes([f])+x.tobytes() for x in r)
        for st in (0,1,2):
            c=zlib.compressobj(9,8,15,9,st); z=c.compress(raw)+c.flush()
            if best is None or len(z)<len(best): best=z
    ch=lambda t,d: struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d))
    b=b'\x89PNG\r\n\x1a\n'+ch(b'IHDR',struct.pack('>IIBBBBB',w,h,depth,3,0,0,0))+ch(b'PLTE',bytes(v for c in pal for v in c))+ch(b'IDAT',best)+ch(b'IEND',b'')
    open(path,'wb').write(b); return len(b),len(pal)
n=sys.argv[2]; ink,out=plate(n); print(n,ink.shape[::-1],*png(ink,out,f'{sys.argv[1]}/{n}.png'))
