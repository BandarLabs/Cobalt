"""Reference copy of the calendar rules, used to check the app's own."""
import datetime as D
def easter(y):
    a=y%19;b=y//100;c=y%100;d=b//4;e=b%4;f=(b+8)//25;g=(b-f+1)//3;h=(19*a+b-d-g+15)%30;i=c//4;k=c%4;l=(32+2*e+2*i-h-k)%7;m=(a+11*h+22*l)//451
    mo=(h+l-7*m+114)//31;da=(h+l-7*m+114)%31+1
    return D.date(y,mo,da)
one=D.timedelta(1)
def wd(d): return (d.weekday()+1)%7
def advent(y): 
    x=D.date(y,12,24); return x-wd(x)*one-21*one
FIX=[(1,18,'peterconf'),(1,25,'paulconv'),(2,2,'present'),(2,24,'matthias'),(3,19,'joseph'),(3,25,'annun'),(4,25,'mark'),(5,1,'philip'),(5,31,'visit'),(6,11,'barnabas'),(6,24,'baptist'),(6,29,'peterpaul'),(7,4,'independence'),(7,22,'magdalene'),(7,25,'james'),(8,6,'transfig'),(8,15,'mary'),(8,24,'barthol'),(9,14,'cross'),(9,21,'matthew'),(9,29,'michael'),(10,18,'luke'),(10,23,'jamesj'),(10,28,'simon'),(11,1,'saints'),(11,30,'andrew'),(12,21,'thomas')]
FIRST={'present','transfig','saints'}
EVE={'present','annun','visit','baptist','transfig','cross','saints'}
def feasts(y):
    e=easter(y); palm=e-7*one; low=e+7*one; ash=e-46*one; asc=e+39*one
    out={}; late=[]
    # A feast that can keep its own day does, so a displaced one never pushes
    # another along. The displaced ones follow in the order they fell.
    for m,dd,k in FIX:
        d=D.date(y,m,dd)
        if k not in FIRST and (palm<=d<=low or wd(d)==0 or d in(ash,asc)): late.append((d,k))
        else: out[d]=k
    for d,k in late:
        if palm<=d<=low: d=low+one
        while wd(d)==0 or d in(ash,asc) or d in out: d+=one
        out[d]=k
    nov=D.date(y,11,1); th=nov+((4-wd(nov))%7+21)*one
    out[th]='thanks'
    s=[D.date(y,12,26)+i*one for i in range(3)]; ks=['stephen','john','innocents']; sh=0
    for d,k in zip(s,ks):
        if wd(d)==0: sh=1
        out[d+sh*one]=k
    return out
def proper(d):
    """The numbered Proper whose date lies closest to d."""
    x=(d-D.date(d.year,5,11)).days
    return (x+3)//7+1
def day(d):
    """(year, am key, pm key) with the season's own table; feasts laid over it."""
    y=d.year; ly=y+1 if d>=advent(y) else y; cyc=1 if ly%2 else 2
    w=wd(d); am=None;pm=None
    md=(d.month,d.day); e=easter(y); ash=e-46*one; pent=e+49*one
    if d.month==12 and d>=advent(y):
        if d.day<24: am=f'a{(d-advent(y)).days//7+1}.{w}'
        elif d.day==24: am='d1224' if w else 'a4.0'; pm='d1224e'
        elif d.day==25: am='d1225'
        else:
            am='x1' if w==0 else f'd12{max(d.day,29)}'
            if d.day==31: pm='d1231e'
    elif d>=advent(y): am=f'a{(d-advent(y)).days//7+1}.{w}'
    elif d.month==1 and d.day<=12 and (d.day<=6 or d< D.date(y,1,7)+((0-wd(D.date(y,1,7)))%7)*one):
        am='x2' if w==0 and 1<d.day<6 else f'd01{d.day:02d}'
        if d.day==5: pm='d0105e'
        if d.day>6 and w==6: pm='e1e'
    elif d<ash-3*one:
        s=D.date(y,1,7); s+=((0-wd(s))%7)*one
        am=f'e{(d-s).days//7+1}.{w}'
    elif d<ash+4*one: am=f'el.{w}'
    elif d<e-7*one: am=f'l{(d-(ash+4*one)).days//7+1}.{w}'
    elif d<e: am=f'h.{w}'
    elif d<e+7*one: am=f'k.{w}'
    elif d<pent:
        am=f's{(d-e).days//7+1}.{w}'
        if d==e+38*one: pm='asce'
        if d==pent-one: pm='pene'
    elif d==pent: am='pen'
    elif d==pent+7*one: am='tri'
    else:
        sun=d-w*one; am=f'p{proper(sun)}.{w}'
        if d==pent+6*one: pm='trie'
    return cyc,am,pm or am
def full(d):
    c,am,pm=day(d); f=feasts(d.year); g=f.get(d); t=f.get(d+one)
    if g: am=pm=g
    # The evening of Ascension Day stays its own.
    if t in EVE and not (wd(d)==0 and t not in FIRST) and pm not in('d1224e',) and am!='s6.4': 
        pm=t+'e' if not g else pm
    return c,am,pm,g
if __name__=='__main__':
    for x in ['2026-12-25','2026-12-27','2026-05-24','2026-05-26','2026-05-31','2026-11-22','2027-02-10','2008-03-31','2008-04-01']: print(x,full(D.date.fromisoformat(x)))
