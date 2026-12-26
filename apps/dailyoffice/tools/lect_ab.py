"""Compares the PDF's lectionary with a second transcription of it."""
import json,re
from lect_a import *
A=parse()
def Bload():
    b={}
    for y in (1,2):
        for r in json.load(open(D+f'rl{y}.json')):
            wk=r.get('week') or r.get('season')
            d=r['day']; d=re.sub(r'^(Jan|Dec) (\d+)$',r'\1. \2',d)
            t=r.get('title','')
            for pat,name in [('Christmas Day$','Christmas Day'),('First Sunday after Christmas','First Sunday after Christmas'),('^The Holy Name','Holy Name'),('Second Sunday after Christmas','Second Sunday after Christmas'),('^The Epiphany, or','Epiphany'),('^Ash Wed','Ash Wednesday'),('Palm Sunday','Palm Sunday'),('Maundy','Maundy Thursday'),('Good Fri','Good Friday'),('Holy Sat','Holy Saturday'),('Easter Day$','Easter Day'),('^Ascension Day','Ascension Day'),('^The Day of Pent','The Day of Pentecost'),('Trinity Sunday$','Trinity Sunday'),('^Eve of 1 Ep','Eve of 1 Epiphany'),('^Eve of Trin','Eve of Trinity Sunday')]:
                if re.search(pat,t) and not (t.startswith('Eve') and not name.startswith('Eve')): d=name
            if wk=='Ash Wednesday and Following': wk='Week of Last Epiphany'
            if wk in ('Pentecost','The Season after Pentecost'): wk='Week of 7 Easter'
            r['psalms'].setdefault('morning',[]);r['psalms'].setdefault('evening',[])
            if isinstance(r['lessons'].get('evening'),dict) and d not in('Palm Sunday','Easter Day'):
                e={'Dec. 24':'Christmas Eve','Dec. 31':'Eve of Holy Name','Jan. 5':'Eve of Epiphany','Wednesday':'Eve of Ascension','Saturday':'Eve of Pentecost'}.get(d)
                if e:
                    b.setdefault((y,wk),[]).append((e,{'psalms':{'morning':[],'evening':r['psalms']['evening']},'lessons':r['lessons']['evening']}))
                    r={'psalms':{'morning':r['psalms']['morning'],'evening':[]},'lessons':r['lessons']['morning']}
            b.setdefault((y,wk),[]).append((d,r))
    return b
B=Bload()
if __name__=='__main__':
    aw={}
    for (y,w,d),v in A.items(): aw.setdefault((y,w),[]).append(d)
    for k in aw:
        if k not in B: print('A only',k,aw[k])
    for k in B:
        if k not in aw: print('B only',k,[d for d,_ in B[k]])
    n=0
    for (y,w,d),v in A.items():
        m=[r for dd,r in B.get((y,w),[]) if dd==d]
        if not m: print('no B',(y,w,d)); continue
        r=m[0]; ps=split_ps(v['ps'])
        les=[x for x in re.split(r'\s*\uf076\s*|\s{3,}','   '.join(v['les'])) if x]
        l=r['lessons']; l={**l['morning'],**{'e'+k:v for k,v in l['evening'].items()}} if 'morning' in l else l
        bl=[norm(x if isinstance(x,str) else str(x)) for x in l.values()]
        al=[norm(x) for x in les]
        bp=[nps(', '.join(r['psalms']['morning'])),nps(', '.join(r['psalms']['evening']))]
        ap=[nps(x) for x in ps]
        if d.startswith('Eve of Ep'): ap=['','29,98']
        n+=1
        for i in range(max(len(al),len(bl))):
            a=al[i] if i<len(al) else None; b=bl[i] if i<len(bl) else None
            if a!=b: print(y,w,d,'L%d'%i,'A',a,'| B',b)
        for i in (0,1):
            if (ap+['',''])[i]!=bp[i]: print(y,w,d,'P%d'%i,'A',(ap+['',''])[i],'| B',bp[i])
    print(n)
