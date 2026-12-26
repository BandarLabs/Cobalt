# Clean black-and-paper masters from the scans: straightened to one size, dust removed.
import sys
from PIL import Image, ImageOps, ImageFilter
import numpy as np
from scipy import ndimage as nd
# name: scan, box in the scan, width of the master
M=dict(tea=('tea',(20,40,2640,1990),1440),armchair=('armchair',(0,0,1332,1500),1200),country=('country',(15,8,990,662),1440),
 turtle=('turtle',(75,420,2590,2000),1320),humpty=('humpty',(170,60,1760,1030),1320),chessmen=('chessmen',(25,25,1205,860),1320),
 train=('train',(20,15,1360,1010),1320),rabbit=('rabbit',(60,200,1860,1500),1320),footmen=('footmen',(80,420,2345,1900),1320))
def make(n):
    s,b,w=M[n]; i=Image.open('full/'+s+'.img').convert('L').crop(b); h=round(i.height*w/i.width)
    k=2; i=i.resize((w*k,h*k),Image.LANCZOS if i.width<w*k else Image.BOX)
    if n=='country': i=i.filter(ImageFilter.GaussianBlur(1.6))
    a=np.array(ImageOps.autocontrast(i,cutoff=(2,8)))
    ink=a<(150 if n!='humpty' else 165)
    ink=ink.reshape(h,k,w,k).sum((1,3))>=2
    lab,c=nd.label(ink,np.ones((3,3))); sz=np.bincount(lab.ravel()); ink&=sz[lab]>=5   # dust
    lab,c=nd.label(~ink); sz=np.bincount(lab.ravel()); ink|=(sz[lab]<=2)&~ink
    Image.fromarray(np.where(ink,0,255).astype('uint8')).save(f'm/{n}.png'); return ink
import zlib,lzma
for n in (sys.argv[1:] or M):
    ink=make(n); p=np.packbits(ink,axis=1); up=p.copy(); up[1:]^=p[:-1]
    print(n,ink.shape[::-1],'ink %.2f'%ink.mean(),'raw',p.size,'deflate',len(zlib.compress(p.tobytes(),9)),'up',len(zlib.compress(up.tobytes(),9)),'lzma',len(lzma.compress(p.tobytes())))
