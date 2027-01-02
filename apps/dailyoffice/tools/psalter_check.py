"""Compares the psalter, word for word, with the PDF."""
import re,difflib
from build_psalter import final
import unicodedata
F=final()
t=unicodedata.normalize('NFKC',open('../dl/bcp79.txt').read())
a=t.index('First Day: Morning Prayer'); b=t.index('Prayers and',a)
out=[]
for ln in t[a:b].split('\n'):
    s=ln.strip()
    if not s or s.startswith('=====') or re.match(r'^(\d+ )?Psalms? [\d, :]+( \d+)?$',s) or re.match(r'^\d+ Psalms? ',s): continue
    if re.match(r'^((Psalm \d+: )?Part I|(First|Second|Third|Fourth|Fifth|Sixth|Seventh|Eighth|Ninth|Tenth|Eleventh|Tw|Th)\S*( |-\S+ )Day: |Book )',s): continue
    out.append(s)
def words(x):
    x=re.sub(r'\bL ord\b','LORD',x); x=re.sub(r'\bG od\b','GOD',x);x=re.sub(r'\bY ahweh\b','YAHWEH',x)
    x=x.replace('`','')
    x=x.replace('’',"'").replace('‘',"'").replace('“','"').replace('”','"').replace('—','-').replace('--','-')
    return re.findall(r"[^\W\d_]+|\d+|[^\s\w]",x)
B=words(' '.join(out)); A=[]
for n in F:
    A+=words(f'{n} {F[n][0]}')
    for v,l in F[n][1].items(): A+=words(f'{v} '+' '.join(l))
print(len(A),len(B))
i=k=0;W=400
while i<len(A) or k<len(B):
    a=A[i:i+W];b=B[k:k+W]
    sm=difflib.SequenceMatcher(None,a,b,autojunk=False)
    last=[m for m in sm.get_matching_blocks() if m.size>8]
    end=(i+W>=len(A) and k+W>=len(B)); m=last[-1]
    ea,eb=(len(a),len(b)) if end else (m.a+m.size,m.b+m.size)
    for t_,p,q,r,u in sm.get_opcodes():
        if t_!='equal' and (end or q<=m.a): print(t_,' '.join(a[max(0,p-5):p]),'|',a[p:q][:14],'->',b[r:u][:14],'|',' '.join(a[q:q+4]))
    i+=ea;k+=eb
