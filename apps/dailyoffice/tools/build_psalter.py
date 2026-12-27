"""Set the psalter as one text file: '#n Latin title', then 'v<TAB>line|line'."""
import re
from psalms import ps
fix=0
def sub(n,v,a,b):
    global fix
    j='\n'.join(ps[n]['v'][v]); assert a in j,(n,v,a,j); ps[n]['v'][v]=j.replace(a,b).split('\n'); fix+=1
# Psalm 148: verse 4 stands on the end of a line of verse 3.
v=ps[148]['v']; j=v[3]; i=[k for k,l in enumerate(j) if re.search(r'\s4\s+Praise him, heaven',l)][0]
a,b=re.split(r'\s4\s+(?=Praise him, heaven)',j[i]); tail=[b]+j[i+1:]; v[3]=j[:i]+[a]
rest={4:[]};c=4
for l in tail:
    m=re.match(r'^(\d+)\s+(.*)$',l)
    if m and int(m.group(1))==c+1: c+=1;rest[c]=[m.group(2)]
    else: rest[c].append(l)
v.update(rest)
# Words settled against a second transcription of the same book.
sub(9,17,'all the people that','all the peoples that')
sub(12,5,'misery, “','misery, *')
sub(75,2,'God; *','God; *') if False else None
ps[75]['v'][10]=ps[75]['v'][10][:2]
for n,k in ((51,3),(79,1),(80,8)): ps[n]['v'][k]=[l for l in ps[n]['v'][k] if l.strip()!='.']
sub(80,8,'planted it.','planted it.')
sub(89,18,'The Holy','the Holy'); sub(115,6,'ears but','ears, but')
sub(116,6,'soul. *','soul, *'); sub(150,3,'Praise him with lyre','praise him with lyre')
sub(71,8,'` Let','Let')
def show(n,v): return ' | '.join(ps[n]['v'][v])
if __name__=='__main__':
    for n,v in [(9,17),(12,5),(75,2),(40,2),(80,8),(89,18),(115,6),(116,6),(116,7),(150,3),(4,8),(48,8),(71,8),(41,1)]: print(n,v,show(n,v))
    three=0
    for n in ps:
        for v,l in ps[n]['v'].items():
            s=' | '.join(l)
            if s.count('*')!=1: print('STAR',n,v,s)
            if len(l)>2: three+=1
            st=[i for i,x in enumerate(l) if x.endswith('*')]
            if not st and s.count('*')==1: print('MID',n,v,s)
            for x in l:
                if re.search(r"\s\d+\s|^[)\d]|[ΦΠ`]",x): print('ODD',n,v,x)
                if len(x)<12: print('SHORT',n,v,s)
    print('long',three)

def curl(s):
    s=s.replace('Φ','æ').replace('Π','è')
    s=re.sub(r"(?<=\w)'(?=\w)",'’',s); s=re.sub(r'(^|[\s(—“])"',r'\1“',s); s=s.replace('"','”'); s=re.sub(r"(^|[\s(—“])'",r'\1‘',s).replace("'",'’')
    return re.sub(r'\s+',' ',s).strip()
def final():
    out={}
    for n in sorted(ps):
        d={k:[curl(x) for x in l] for k,l in ps[n]['v'].items()}
        out[n]=(curl(ps[n]['title']),d)
    return out
# The book's own rule is that small capitals stand for the Divine Name. Both
# transcriptions drop them in a few verses, so those follow the rule.
DIVINE=[(24,1),(24,5),(26,1),(27,18),(33,11),(74,17),(75,8),(94,12),(109,20),(112,1),(112,7),(115,16),(116,17),(118,23),(118,26),(137,4),(150,6)]
for n,k in DIVINE:
    j='\n'.join(ps[n]['v'][k]); assert re.search(r'\bLord\b',j)
    ps[n]['v'][k]=re.sub(r'\bLord\b','LORD',j).split('\n')
# The parts of the long psalms, with their titles, from the 2007 printing. Each opens
# at a verse and is written before it as '%name<TAB>Latin title'.
PARTS={
    18:[(1, 'Part I', 'Diligam te, Domine'), (21, 'Part II', 'Et retribuet mihi')],
    37:[(1, 'Part I', 'Noli æmulari'), (19, 'Part II', 'Novit Dominus')],
    78:[(1, 'Part I', 'Attendite, popule'), (40, 'Part II', 'Quoties exacerbaverunt')],
    89:[(1, 'Part I', 'Misericordias Domini'), (19, 'Part II', 'Tunc locutus es')],
    105:[(1, 'Part I', 'Confitemini Domino'), (23, 'Part II', 'Et intravit Israel')],
    106:[(1, 'Part I', 'Confitemini Domino'), (19, 'Part II', 'Et fecerunt vitulum')],
    107:[(1, 'Part I', 'Confitemini Domino'), (33, 'Part II', 'Posuit flumina')],
    119:[(1, 'Aleph', 'Beati immaculati'), (9, 'Beth', 'In quo corrigit?'), (17, 'Gimel', 'Retribue servo tuo'), (25, 'Daleth', 'Adhæsit pavimento'), (33, 'He', 'Legem pone'), (41, 'Waw', 'Et veniat super me'), (49, 'Zayin', 'Memor esto verbi tui'), (57, 'Heth', 'Portio mea, Domine'), (65, 'Teth', 'Bonitatem fecisti'), (73, 'Yodh', 'Manus tuæ fecerunt me'), (81, 'Kaph', 'Defecit in salutare'), (89, 'Lamedh', 'In æternum, Domine'), (97, 'Mem', 'Quomodo dilexi!'), (105, 'Nun', 'Lucerna pedibus meis'), (113, 'Samekh', 'Iniquos odio habui'), (121, 'Ayin', 'Feci judicium'), (129, 'Pe', 'Mirabilia'), (137, 'Sadhe', 'Justus es, Domine'), (145, 'Qoph', 'Clamavi in toto corde meo'), (153, 'Resh', 'Vide humilitatem'), (161, 'Shin', 'Principes persecuti sunt'), (169, 'Taw', 'Appropinquet deprecatio')],
}
if __name__=='__main__':
    import os
    os.makedirs('out',exist_ok=True)
    with open('out/psalter.txt','w') as f:
        for n,(t,d) in final().items():
            f.write(f'={n}\t{t}\n')
            opens={k:(a,b) for k,a,b in PARTS.get(n,[])}
            for k,l in d.items():
                if k in opens: f.write('%{}\t{}\n'.format(*opens[k]))
                f.write(f'{k}\t{"|".join(l)}\n'.replace('LORD’S','LORD’s'))
