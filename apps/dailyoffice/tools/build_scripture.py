"""Keep the verses the lectionary appoints, with their paragraphs and lines."""
import re,glob,sys
from build_lectionary import lines,BKS
FILE={'Gen':'GEN','Exod':'EXO','Lev':'LEV','Num':'NUM','Deut':'DEU','Josh':'JOS','Judg':'JDG','Ruth':'RUT','1 Sam':'1SA','2 Sam':'2SA','1 Kgs':'1KI','2 Kgs':'2KI','1 Chr':'1CH','2 Chr':'2CH','Ezra':'EZR','Neh':'NEH','Esth':'EST','Job':'JOB','Prov':'PRO','Eccl':'ECC','Song':'SNG','Isa':'ISA','Jer':'JER','Lam':'LAM','Bar':'BAR','Ezek':'EZK','Dan':'DAN','Hos':'HOS','Joel':'JOL','Amos':'AMO','Obad':'OBA','Jonah':'JON','Mic':'MIC','Nah':'NAM','Hab':'HAB','Zeph':'ZEP','Hag':'HAG','Zech':'ZEC','Mal':'MAL','2 Esd':'2ES','Wis':'WIS','Sir':'SIR','1 Macc':'1MA','2 Macc':'2MA','Matt':'MAT','Mark':'MRK','Luke':'LUK','John':'JHN','Acts':'ACT','Rom':'ROM','1 Cor':'1CO','2 Cor':'2CO','Gal':'GAL','Eph':'EPH','Phil':'PHP','Col':'COL','1 Thess':'1TH','2 Thess':'2TH','1 Tim':'1TI','2 Tim':'2TI','Titus':'TIT','Phlm':'PHM','Heb':'HEB','Jas':'JAS','1 Pet':'1PE','2 Pet':'2PE','1 John':'1JN','2 John':'2JN','3 John':'3JN','Jude':'JUD','Rev':'REV'}
ONE={'Obad','Phlm','2 John','3 John','Jude'}
def cite(c,last=None):
    """Segments of a citation: (optional, c1, v1, c2, v2)."""
    b=next(b for b in sorted(BKS,key=len,reverse=True) if c.startswith(b+' ')); s=c[len(b)+1:]
    out=[];ch=1 if b in ONE else None;opt=False
    for tok in re.findall(r'[()]|[^(),]+',s):
        if tok=='(': opt=True;continue
        if tok==')': opt=False;continue
        if re.fullmatch(r'\d+:',tok): ch=int(tok[:-1]);continue
        m=re.fullmatch(r'(?:(\d+):)?(\d+)[abc]?(?:-(?:(\d+):)?(\d+)[abc]?)?',tok); assert m,(c,tok)
        c1=int(m[1]) if m[1] else ch; assert c1,(c,tok)
        v1=int(m[2]); c2=int(m[3]) if m[3] else c1; v2=int(m[4]) if m[4] else v1
        assert (c1,v1)<=(c2,v2),(c,tok); ch=c2; out.append((opt,c1,v1,c2,v2))
    return b,out
def usfm(code):
    f=glob.glob(f'../dl/webu/*-{code}engwebu.usfm')[0]; t=open(f).read()
    t=re.sub(r'\\f .*?\\f\*','',t,flags=re.S); t=re.sub(r'\\x .*?\\x\*','',t,flags=re.S)
    t=re.sub(r'\\\+?w ([^|\\]*)(?:\|[^\\]*)?\\\+?w\*',r'\1',t)
    t=re.sub(r'\\\+?wh ([^|\\]*)(?:\|[^\\]*)?\\\+?wh\*',r'\1',t)
    t=re.sub(r'\\\+?(wj|qs|bk|k|fq|nb)\*','',t); t=re.sub(r'\\\+?(wj|qs|bk|k)\s','',t)
    V={};c=0;v=None;pend='¶'
    for m in re.finditer(r'\\c (\d+)|\\v (\d+)(?:-\d+)?\s|\\([a-z]+\d?)\b ?|([^\\]+)',t):
        if m[1]: c=int(m[1]);v=None;pend='¶'
        elif m[2]: v=int(m[2]); V[c,v]=pend; pend=''
        elif m[3]:
            k=m[3]
            if k in('p','m','pi1','mi','li1','ili','nb','pc','b','sp'): pend='¶' if k!='nb' else pend
            elif k=='q1' : pend='¶' if pend=='¶' else '|'
            elif k in('q2','q3','q'): pend='¶' if pend=='¶' else '|>'
            elif k in('s1','ms1','d','mt1','h','toc1','toc2','toc3','id','ide','cl','cp','mt2','mt3','is1','ip','fl'): v=None
            else: print('marker',code,k)
        elif m[4]:
            x=re.sub(r'\s+',' ',m[4])
            if v is None or not x.strip():
                if v is not None and x.strip()=='' and V[c,v] and not V[c,v].endswith((' ','¶','|','>')): V[c,v]+=' '
                continue
            if pend: V[c,v]=V[c,v].rstrip()+pend; pend=''
            if V[c,v].endswith(('¶','|','>')): x=x.lstrip()
            V[c,v]+=x
    return {k:re.sub(r'\s+',' ',s).strip() for k,s in V.items()}
if __name__=='__main__':
    need={};books={}
    cits=[]
    for l in lines():
        for r in l.split('\t')[4].split(';'):
            if r not in('am','pm'): cits.append((l.split('\t')[:2],r))
    miss=0
    for who,r in cits:
        b,seg=cite(r)
        if b not in books:
            books[b]=usfm(FILE[b])
            if b=='Rom':
                # This translation prints the closing doxology at the end of chapter
                # 14. The lectionary reads it as 16:25-27, where most Bibles have it.
                for i in range(3): books[b][16,25+i]=books[b].pop((14,24+i))
            # Verses this translation gives only in a footnote stay out.
            for k in [k for k,s in books[b].items() if not s.strip('¶|> ')]: del books[b][k]
        V=books[b]
        for o,c1,v1,c2,v2 in seg:
            for e in ((c1,v1),(c2,v2)):
                if e not in V: print('MISSING',who,r,e,'last',max(v for (c,v) in V if c==e[0]) if any(c==e[0] for c,_ in V) else None); miss+=1
            for k in V:
                if (c1,v1)<=k<=(c2,v2): need.setdefault(b,set()).add(k)
    out=[]
    for b in BKS:
        if b not in need: continue
        out.append('#'+b); ch=0
        for (c,v) in sorted(need[b]):
            if c!=ch: out.append(f'={c}'); ch=c
            s=books[b][c,v]
            if '\\' in s or not s.strip('¶|> '): print('BAD',b,c,v,s[:80])
            out.append(f'{v} {s}')
    t='\n'.join(out)+'\n'; open('out/scripture.txt','w').write(t); print(len(t.encode()),len(cits),miss,sum(map(len,need.values())))
    from collections import Counter
    print(Counter(ch for ch in t if ord(ch)>127).most_common(60))
