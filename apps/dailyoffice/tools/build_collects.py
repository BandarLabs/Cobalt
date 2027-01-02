"""Contemporary collects, one per line: key<TAB>text. Checked word for word against the PDF."""
import re,unicodedata,sys
t=open('../dl/collect_contemp.txt').read().replace('\xa0',' ')
t=re.sub(r"Lord’s Day(Proper 13)",r"Lord’s Day\n\1",t)
t=re.sub(r'(otherwise appointed\.)(?=\S)',r'\1\n\n',t)
L=[l.strip() for l in t.split('\n')]
SUN=['First','Second','Third','Fourth','Fifth','Sixth','Seventh','Eighth']
H=[(f'a{i+1}',f'{SUN[i]} Sunday of Advent') for i in range(4)]
H+=[('xmas','The Nativity of Our Lord'),('x1','First Sunday after Christmas Day'),('hn','The Holy Name '),('x2','Second Sunday after Christmas Day'),('ep','The Epiphany ')]
H+=[(f'e{i+1}',f'{SUN[i]} Sunday after the Epiphany') for i in range(8)]+[('el','Last Sunday after the Epiphany'),('aw','Ash Wednesday')]
H+=[(f'l{i+1}',f'{SUN[i]} Sunday in Lent') for i in range(5)]+[('h0','Sunday of the Passion')]
H+=[('h1','Monday in Holy Week'),('h2','Tuesday in Holy Week'),('h3','Wednesday in Holy Week'),('h4','Maundy Thursday'),('h5','Good Friday'),('h6','Holy Saturday'),('k0','Easter Day')]
H+=[(f'k{i+1}',f'{d} in Easter Week') for i,d in enumerate(['Monday','Tuesday','Wednesday','Thursday','Friday','Saturday'])]
H+=[(f's{i+1}',f'{SUN[i]} Sunday of Easter') for i in range(1,6)]+[('asc','Ascension Day'),('s7','Seventh Sunday of Easter'),('pen','The Day of Pentecost'),('tri','First Sunday after Pentecost')]
H+=[(f'p{i}',f'Proper {i} ') for i in range(1,30)]
H+=[('andrew','Saint Andrew'),('thomas','Saint Thomas'),('stephen','Saint Stephen'),('john','Saint John '),('innocents','The Holy Innocents'),('peterconf','Confession of Saint Peter'),('paulconv','Conversion of Saint Paul'),('present','The Presentation'),('matthias','Saint Matthias'),('joseph','Saint Joseph'),('annun','The Annunciation'),('mark','Saint Mark'),('philip','Saint Philip and'),('visit','The Visitation'),('barnabas','Saint Barnabas'),('baptist','The Nativity of Saint John'),('peterpaul','Saint Peter and'),('independence','Independence Day'),('magdalene','Saint Mary Magdalene'),('james','Saint James '),('transfig','The Transfiguration'),('mary','Saint Mary the Virgin'),('barthol','Saint Bartholomew'),('cross','Holy Cross Day'),('matthew','Saint Matthew'),('michael','Saint Michael and'),('luke','Saint Luke'),('jamesj','Saint James of'),('simon','Saint Simon and'),('saints','All Saints’ Day'),('thanks','Thanksgiving Day'),('end','The Common of Saints')]
pos=[];i=0
for k,h in H:
    j=i
    while not (L[j]+' ').startswith(h): 
        j+=1
        assert j<len(L),(k,h,L[i:i+20])
    pos.append((k,j)); i=j+1
C={}
for (k,a),(_,b) in zip(pos,pos[1:]):
    seg=L[a+1:b]; txt=' '.join(seg)
    # A collect runs from a capital after a break to its Amen.
    found=[];cur=[]
    blocks=re.split(r'\n\s*\n','\n'.join(seg))
    cur=''
    for bl in blocks:
        s=re.sub(r'\s+',' ',bl).strip()
        if not s: continue
        if not cur and re.match(r'^(Preface|or this$|This |The Proper|The preceding|The Collect|The Liturgy|Wednesday, Friday|Ember|Rogation|On the week|No Proper|Directions|The Season|In the event|For the|The Wednes|Of |At |The festival|Holy Days|Of$|Traditional|When a Vigil|Either)',s): continue
        cur=(cur+' '+s).strip()
        m=re.search(r'Amen\.?\s*(Preface.*)?$',cur)
        if m: found.append(re.sub(r'\s*Preface.*$','',cur)); cur=''
    if cur: print('LEFT',k,cur[:200])
    C[k]=found
REPL=[("your people; Grant","your people: Grant"),("Holy Spirt","Holy Spirit"),("Spirit,, one","Spirit, one"),("and for ever Amen","and for ever. Amen")]
def curl(s):
    s=re.sub(r"(?<=\w)'(?=\w|\s)",'’',s); return re.sub(r'\s+',' ',s)
for k in C:
    C[k]=[curl(re.sub(r'\bAmen$','Amen.',x)) for x in C[k]]
    for a,b in REPL: C[k]=[x.replace(a,b) for x in C[k]]
def write(path):
    pick={'xmas':2,'k0':0,'asc':0,'pen':0}
    with open(path,'w') as f:
        for k,v in C.items():
            f.write(f"{k}\t{v[pick.get(k,0)]}\n")
        f.write(f"xmaseve\t{C['xmas'][1]}\n")
if __name__=='__main__':
    write('out/collects.txt')
    pdf=unicodedata.normalize('NFKC',open('../dl/bcp79.txt').read())
    a=pdf.index('Collects: Contemporary'); 
    W=lambda s:re.findall(r'\w+|[^\w\s]',s.replace("'",'’').replace('“','"').replace('”','"'))
    P=W(re.sub(r'\n(=====\d+|.*Contemporary( \d+)?|\d+ .*Contemporary.*)(?=\n)','',pdf)); PS=' '.join(P)
    PL=re.sub(r'[^\w ]','',PS);PL=re.sub(r' +',' ',PL)
    for k,f in C.items():
        print(k,len(f),end='; ')
        for x in f:
            s=' '.join(W(x))
            if s not in PS:
                s2=re.sub(r' +',' ',re.sub(r'[^\w ]','',s)).strip()
                print('\n ** ',k,'PUNCT' if s2 in PL else 'WORDS',x)
