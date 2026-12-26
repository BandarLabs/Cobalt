"""Shared tidying of citations, so that two printings can be compared."""
import re,json,unicodedata
D='../dl/'
BK={'gen':'Gen','genesis':'Gen','exod':'Exod','exodus':'Exod','lev':'Lev','leviticus':'Lev','num':'Num','numbers':'Num','deut':'Deut','deuteronomy':'Deut','joshua':'Josh','josh':'Josh','judges':'Judg','judg':'Judg','ruth':'Ruth','1 samuel':'1 Sam','2 samuel':'2 Sam','1 sam':'1 Sam','2 sam':'2 Sam','1 kings':'1 Kgs','2 kings':'2 Kgs','1 kgs':'1 Kgs','2 kgs':'2 Kgs','2 chronicles':'2 Chr','2 chron':'2 Chr','2 chr':'2 Chr','1 chr':'1 Chr','1 chron':'1 Chr','1 chronicles':'1 Chr','ezra':'Ezra','neh':'Neh','nehemiah':'Neh','esther':'Esth','esth':'Esth','job':'Job','prov':'Prov','proverbs':'Prov','eccles':'Eccl','eccl':'Eccl','ecclesiastes':'Eccl','isa':'Isa','isaiah':'Isa','jer':'Jer','jeremiah':'Jer','lam':'Lam','ezek':'Ezek','ezekiel':'Ezek','dan':'Dan','daniel':'Dan','hosea':'Hos','hos':'Hos','joel':'Joel','amos':'Amos','obadiah':'Obad','obad':'Obad','jonah':'Jonah','micah':'Mic','mic':'Mic','nahum':'Nah','nah':'Nah','hab':'Hab','habakkuk':'Hab','zeph':'Zeph','zephaniah':'Zeph','haggai':'Hag','hag':'Hag','zech':'Zech','zechariah':'Zech','mal':'Mal','malachi':'Mal','ecclus':'Sir','ecclesiasticus':'Sir','sir':'Sir','wisdom':'Wis','wis':'Wis','wisd':'Wis','baruch':'Bar','bar':'Bar','judith':'Jdt','jdt':'Jdt','2 esdras':'2 Esd','2 esd':'2 Esd','1 macc':'1 Macc','2 macc':'2 Macc','matt':'Matt','matthew':'Matt','mark':'Mark','luke':'Luke','john':'John','acts':'Acts','rom':'Rom','romans':'Rom','1 cor':'1 Cor','2 cor':'2 Cor','1 corinthians':'1 Cor','2 corinthians':'2 Cor','gal':'Gal','galatians':'Gal','eph':'Eph','ephesians':'Eph','phil':'Phil','philippians':'Phil','col':'Col','colossians':'Col','1 thess':'1 Thess','2 thess':'2 Thess','1 thessalonians':'1 Thess','1 tim':'1 Tim','2 tim':'2 Tim','2 timothy':'2 Tim','titus':'Titus','philemon':'Phlm','phlm':'Phlm','heb':'Heb','hebrews':'Heb','james':'Jas','jas':'Jas','1 pet':'1 Pet','2 pet':'2 Pet','1 peter':'1 Pet','1 john':'1 John','2 john':'2 John','3 john':'3 John','jude':'Jude','rev':'Rev','revelation':'Rev','song of songs':'Song','song':'Song','tobit':'Tob','tob':'Tob','susanna':'Sus','sus':'Sus'}
def norm(c):
    c=unicodedata.normalize('NFKC',c).replace('–','-').replace('—','-').replace('--','-').replace('*','').strip()
    m=re.match(r'^((?:[123]\s*)?[A-Za-z][A-Za-z ]*?)\.?\s*([\d(\[].*)$',c)
    if not m: return c
    b=re.sub(r'^([123])\s*',r'\1 ',m.group(1).strip().lower())
    if b not in BK: return '??'+c
    return BK[b]+' '+re.sub(r'\s+','',m.group(2)).replace(';',',')
def nps(s):
    s=s.replace('–','-').replace('*','').replace('—','')
    s=re.sub(r'\s+','',s).replace('or','|')
    # split commas outside parens
    out=[];d=0;cur=''
    for ch in s:
        if ch in '([':d+=1
        if ch in ')]':d-=1
        if ch==',' and d==0: out.append(cur);cur=''
        else: cur+=ch
    if cur: out.append(cur)
    return ','.join(out)
def loadA(path='bcp79.txt'):
    t=open(D+path).read()
    a=t.index('Week of 1 Advent'); 
    lines=t[a:].split('\n')
    yr=1;recs={1:[],2:[]};wk=None
    # page header tells the year
    pages=re.split(r'\n=====\d+\n',t)
    out=[]
    for p in pages:
        m=re.search(r'Daily Of+i? ?f?i? ?ce\s+Year (One|Two)|Daily Office Year (One|Two)',p[:80]+p[-60:])
        if not m: continue
        y=1 if 'One' in m.group(0) else 2
        out.append((y,p))
    return out
if __name__=='__main__':
    pg=loadA(); print(len(pg),[y for y,_ in pg])
    raise SystemExit
    B={}
    for y in (1,2):
        for r in json.load(open(D+f'rl{y}.json')):
            if not all(k in r for k in('psalms',)): print(r)
            k=(y,r['week'],r['day'],r.get('title',''))
    from collections import Counter
    bs=set()
    for y in (1,2):
        for r in json.load(open(D+f'rl{y}.json')):
            for x in [json.dumps(r['lessons'])]: 
                for c in re.findall(r'": "([^"]*)"',x):
                    c=c.encode().decode('unicode_escape')
                    n=norm(c)
                    if '??' in n or ' ' not in n: bs.add(c)
    print(bs)
