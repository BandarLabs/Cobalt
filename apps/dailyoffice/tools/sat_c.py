"""Reads the lectionary from saved week pages of an independent church calendar."""
import re,glob,os
from h2t import h2t
from lect_cmp import norm,nps
DAYS=['Sunday','Monday','Tuesday','Wednesday','Thursday','Friday','Saturday']
def week_of(f):
    b=os.path.basename(f).lower().rsplit('.',1)[0]; y=int(b[0]); b=b[1:]
    m=re.match(r'(advent|epiph(?:any)?|lent|easter|propr?(?:er)?|xmas)_?(\d+|l|wk)$',b) or re.match(r'(holy|easter)(wk)$',b)
    if not m: return None
    k,n=m.groups()
    if k=='xmas': return (y,'Christmas')
    if k=='holy': return (y,'Holy Week')
    if k=='easter' and n in('wk','1'): return (y,'Easter Week')
    if k.startswith('epiph'): return (y,'Week of Last Epiphany' if n=='l' else f'Week of {n} Epiphany')
    if k.startswith('prop'): return (y,f'Proper {n}')
    return (y,f'Week of {n} {k.capitalize()}')
def parse():
    out={}
    for f in sorted(glob.glob('../dl/sat/[12]*')):
        w=week_of(f)
        if not w: print('skip',f); continue
        L=h2t(f).split('\n')
        dates=[l for l in L[:8] if re.match(r'^\(.*\d',l)]
        cur=None
        for i,l in enumerate(L):
            m=re.match(r'^(Sunday|Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Easter Day|Palm Sunday|Maundy Thursday|Good Friday|Holy Saturday|Ash Wednesday|Pentecost|Trinity|Christmas|Jan|Dec|Eve of|The |Ascension|Holy Name|Epiphany|First|Second|St\.|SS\.|Confess|Conver|Present|Thanks|Independ|Visit|Trans|All S|Annun|[A-Z])[^\t]*?:?\s*$',l) if not re.search(r'\d:\d|Psalm',l) else None
            if m: cur=l.strip(' :'); 
            if re.match(r'^(AM:?|PM:?|Psalm)\b.*',l) and cur:
                out.setdefault(w,[]).append((cur,l,L[i+1] if i+1<len(L) else '',L[i+2] if i+2<len(L) else ''))
        out.setdefault(w,[]).append(('dates',dates))
    return out
if __name__=='__main__':
    o=parse()
    for w in o:
        print(w,o[w][-1][1])
        for r in o[w][:-1]:
            if isinstance(r[1],str) and r[1].startswith(('AM','PM')): print('   ',r)
