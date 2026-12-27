"""Lists every place where the transcriptions of the lectionary differ."""
import re,os
from lect_a import parse as parseA, split_ps, DAYS
from lect_ab import B
from lect_cmp import norm,nps
import sat_c
from h2t import h2t
def clean(c):
    c=re.sub(r'\*+|\[(AM|PM|for[^\]]*)\]?','',c).strip()
    c=c.replace('Heb:','Heb.').replace('Exodus.','Exodus')
    c=re.sub(r'(\d)[jl]$',r'\1',c); c=re.sub(r'\s*,\s*',',',c)
    n=norm(c); n=n.replace('.',':') if re.search(r'\d\.\d',n) else n
    return n
def lessons_A(v): return [clean(x) for x in re.split(r'\s*\uf076\s*|\s{3,}','   '.join(v['les'])) if x.strip()]
A={}
for k,v in parseA().items(): A[k]=(['']+[] if 0 else [nps(x) for x in split_ps(v['ps'])],lessons_A(v))
def lessons_B(r):
    l=r['lessons']; l={**l['morning'],**{'e'+k:v for k,v in l['evening'].items()}} if 'morning' in l else l
    return [clean(x if isinstance(x,str) else str(x)) for x in l.values()]
Bv={}
for (y,w),L in B.items():
    for d,r in L: Bv[(y,w,d)]=([nps(', '.join(r['psalms']['morning'])),nps(', '.join(r['psalms']['evening']))],lessons_B(r))
BOOKRE=r'(?:[123] )?[A-Z][a-z]+\.? ?(?:of Songs )?'
def sp(s):
    s=re.sub(r'\[(for|For)[^\]]*\]','',s).replace('&',',').replace('*','')
    am=re.search(r'AM:?\s*(?:\[?Psalms?)?(.*?)(?=;?\s*PM|$)',s); pm=re.search(r'PM:?\s*(?:Psalms?)?(.*)$',s)
    f=lambda x: nps(re.sub(r',,+',',',x.strip(' ;:'))).replace('95,','95,',1) if x else ''
    return [f(am.group(1)) if am else '',f(pm.group(1)) if pm else '']
C={}
for (y,w),rows in sat_c.parse().items():
    for r in rows:
        if r[0]=='dates' or not isinstance(r[1],str): continue
        d=next((d for d in DAYS if r[0].startswith(d)),None)
        if not d or (y,w,d) in C: continue
        if not r[1].startswith('AM'): continue
        ls=[clean(x) for x in re.split(r';\s*',r[2]) if x.strip()]
        C[(y,w,d)]=(sp(r[1]),ls)
# bcponline
Dv={}
def parseD():
    pages={'Advent.html':None,'Christmas.html':None,'Easter.html':None,'Epiphany.html':None,'Lent.html':None,'Pentecost.html':None}
    for p in pages:
        f='../dl/bo/'+p
        if not os.path.exists(f): continue
        y=1;w=None;cur=None;seen=set()
        for ln in h2t(f).split('\n'):
            s=ln.replace('--','-').strip()
            if 'Daily Office Year Two' in s: y=2
            if 'Daily Office Year One' in s and 'Two' not in s: pass
            m=re.match(r'^(Week of (\d|Last) (Advent|Epiphany|Lent|Easter)|Proper (\d+)\b|Easter Week|Holy Week|Christmas Day and|The Epiphany and|Ash Wed.* and)',s)
            if m:
                w='Proper '+m.group(4) if m.group(4) else m.group(1)
                if w in seen: y=2
                if y==2 or w not in seen: seen.add(w)
                cur=None; continue
            m=re.match(r'^(Sunday|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday)\s*(.*)$',s)
            if m and w:
                cur=(y,w,m.group(1)); ps=[nps(x) for x in re.split(r'\sv\s|\t v |\tv',m.group(2))]
                Dv[cur]=(ps,[]);continue
            if cur and re.search(r'\d:\d|Jude|Obad|John \d|Philem',s): Dv[cur][1].extend(clean(x) for x in re.split(r'(?<!^)(?<!\b[123])\s(?=(?:[123] )?[A-Z][a-z]+\.? \d|Jude|Obad)',s) if x.strip())
parseD()
if __name__=='__main__':
    print(len(A),len(Bv),len(C),len(Dv))
    n=ok=0
    for k in A:
        a=A[k];b=Bv.get(k);c=C.get(k);d=Dv.get(k)
        for part in (0,1):
            for i in range(max(len(a[part]),len(b[part]) if b else 0)):
                g=lambda s: (s[part][i] if s and i<len(s[part]) else None)
                va,vb,vc,vd=g(a),g(b),g(c),g(d)
                q=lambda x:re.sub(r'[^\w:|]','',(x or '').replace('–','-').replace('-','_')) if x else None
                votes=[q(x) for x in (va,vb,vc,vd) if x]
                if q(vc)==q(va) or (vc and va and vc.startswith(va) and re.match(r'[A-Z]',vc[len(va):])): ok+=1;n+=1;continue
                n+=1
                if len(set(votes))==1: ok+=1; continue
                print(k,'PL'[part]+str(i),'A',va,'| B',vb,'| C',vc,'| D',vd)
    print(n,ok)
