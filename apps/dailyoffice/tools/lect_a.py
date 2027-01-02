"""Reads the two year lectionary out of the text of the PDF."""
import re,json
from lect_cmp import *
DAYS=['Sunday','Monday','Tuesday','Wednesday','Thursday','Friday','Saturday']
SPEC=['Dec. 24','Christmas Eve','Christmas Day','First Sunday after Christmas','Dec. 29','Dec. 30','Dec. 31','Eve of Holy Name','Holy Name','Second Sunday after Christmas','Jan. 2','Jan. 3','Jan. 4','Jan. 5','Eve of Epiphany','Epiphany','Jan. 7','Jan. 8','Jan. 9','Jan. 10','Jan. 11','Jan. 12','Eve of 1 Epiphany','Ash Wednesday','Palm Sunday','Maundy Thursday','Good Friday','Holy Saturday','Easter Day','Eve of Ascension','Ascension Day','Eve of Pentecost','The Day of Pentecost','Eve of Trinity Sunday','Trinity Sunday']
def parse(path='bcp79.txt'):
    recs={}
    for y,p in loadA(path):
        wk=None;cur=None
        for ln in p.split('\n'):
            s=re.sub(r'\s+',' ',ln.strip())
            m=re.match(r'^(Week of (\w+) (Advent|Epiphany|Lent|Easter)|Proper (\d+)\b.*|Christmas Day and Following|The Epiphany and Following|Holy Week|Easter Week|Ash Wednesday and Following.*)$',s)
            if m: wk=m.group(1) if not m.group(4) else 'Proper '+m.group(4); cur=None;continue
            if wk is None: continue
            for l in sorted(DAYS+SPEC,key=len,reverse=True):
                if s.startswith(l) and (len(s)==len(l) or s[len(l)] in ' *') and not re.match(r'^[A-Z].*\d+:\d+',s[len(l):].strip()):
                    key=(y,wk,l)
                    if key in recs: key=(y,wk,l+'#2')
                    # keep raw line for column split
                    raw=ln.strip()[len(l):]
                    cur=key;recs[key]={'ps':raw,'les':[]};break
            else:
                if cur and re.search(r'\d:|^\s*(Jude|Obad|2 John|3 John|Philemon)',s): recs[cur]['les'].append(ln.strip())
                elif cur and s and not s.startswith('=====') and 'Daily Of' not in s: recs[cur].setdefault('x',[]).append(s)
    return recs
def split_ps(raw):
    raw=re.sub(r'^\s*\*','',raw)
    return [x.strip() for x in raw.split('\uf076')]
if __name__=='__main__':
    for f in ('bcp79.txt',):
        r=parse(f); print(len(r))
        for k,v in r.items():
            ps=split_ps(v['ps']); les=[x for x in re.split(r'\s*\uf076\s*|\s{3,}','   '.join(v['les'])) if x]
            if len(ps)!=2 or len(les)!=3 or 'x' in v: print(k,ps,les,v.get('x'))
