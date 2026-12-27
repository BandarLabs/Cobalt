"""Dated week pages: psalms and readings for each day against the app's rules and table."""
import re,datetime as D
from vote import C,clean,sp
import sat_c
from lect_cmp import nps
from calendar_rules import *
from build_lectionary import lines
T={}
for l in lines():
    y,k,a,b,r=l.split('\t'); T[int(y),k]=(a,b,[x for x in r.split(';') if x not in('am','pm')])
MON=['jan','feb','mar','apr','may','jun','jul','aug','sep','oct','nov','dec']
nn=lambda x:re.sub(r'[^\w:|]','',x.replace('–','_').replace('-','_')) if x else ''
DAYS=['Sunday','Monday','Tuesday','Wednesday','Thursday','Friday','Saturday']
from build_lectionary import week as wkey
def week_key(w):
    try: return wkey(w)
    except Exception: return None
raw=sat_c.parse()
KEEP={}; n=full_ok=0; dates=[]; weeks=0
for (y,w),rows in raw.items():
    hd=[r for r in rows if r[0]=='dates'][0][1]
    m=re.search(r'(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]*\.? (\d+).*?(\d{4})',' '.join(hd))
    if not m: continue
    yy=int(m[3]); mo=MON.index(m[1].lower())+1; start=D.date(yy,mo,int(m[2]))
    if mo==12 and yy>=2026 and '2027' in ' '.join(hd): start=D.date(2026,12,int(m[2]))
    if w=='Christmas': continue
    if w=='Week of 1 Lent' and y==1: start=D.date(2027,2,14)  # the page carries the date of the week before
    if wd(start)!=0: print('not Sunday',y,w,hd); continue
    weeks+=1
    for i,dn in enumerate(DAYS):
        d=start+i*one; c=C.get((y,w,dn))
        if not c: continue
        cyc,am,pm=day(d)
        if am.startswith('d12') : continue
        t=T[cyc,am]; got=[nn(t[0]),nn(T[cyc,pm][1])]+[nn(x) for x in t[2]]
        exp=[nn(c[0][0]),nn(c[0][1])]+[nn(x) for x in c[1]]
        n+=1; assert cyc==y,(d,y,cyc)
        # a name of the day can run on after the last reading on a page
        ok=[a==b or (b and a.startswith(b[:-1]) and False) or (len(b)>len(a) and b.startswith(a) and b[len(a)].isupper()) for a,b in zip(got,exp)]
        if all(ok) and len(got)==len(exp): full_ok+=1; dates.append(d); KEEP[d]=c
        else: print(d,am,[(a,b) for a,b,o in zip(got+['']*3,exp+['']*3,ok+[False]*3) if not o and (a or b)])
print('weeks',weeks,'days',n,'every psalm and reading the same',full_ok, min(dates),max(dates))

with open('out/checked_days.txt','w') as f:
    f.write('# Psalms and readings as published for each date by a separate source.\n')
    for d in sorted(set(dates)):
        c=KEEP[d]; f.write(f"{d}\t{c[0][0]}\t{c[0][1]}\t{';'.join(re.sub(r'(?<=[0-9abc])[A-Z].*$','',x) for x in c[1])}\n")
