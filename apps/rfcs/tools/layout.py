#!/usr/bin/env python3
"""Tells the sentences of a memo from its drawings.

This is where the rules in src/line.rs and src/layout.rs were worked out. It
is kept so they can be tried on a memo without building the application, and
measured again when they are changed.

    python3 -I tools/layout.py memo.txt 9110
        prints what the memo is taken to be made of.
    python3 -I tools/layout.py --score memo.txt memo.xml 9110
        counts the lines that came out wrong, for a memo whose authors
        published the marked-up copy. That copy says which lines are drawings.

Both files come from https://www.rfc-editor.org/rfc/rfcN.txt and rfcN.xml.
"""
import sys
MARGIN=72
def clean(text):
    text=text.lstrip('\ufeff').replace('\r\n','\n').replace('\r','\n')
    out=[]
    for line in text.split('\n'):
        s=''
        for c in line:
            if c=='\t': s+=' '*(8-len(s)%8)
            elif c=='\b': s=s[:-1]
            elif c=='\f': s+='\f'
            elif ord(c)<32 or c=='\u200b' : pass
            elif c=='\u00a0': s+=' '
            else: s+=c
        out.append(s.rstrip(' '))
    return '\n'.join(out)
def indent(l): return len(l)-len(l.lstrip(' '))
def key(l): return ''.join(c for c in l.lower() if c.isalpha())
def pagemark(l):
    low=l.lower()
    for op in ('[page','[ page'):
        at=low.find(op)
        if at>=0 and low.find(']',at)>0: return True
    t=l.strip()
    return False
def names_rfc(l,n):
    # "RFC 768", "RFC #822", "Request for Comments: 1"
    up=l.upper(); at=up.find('RFC')
    while at>=0:
        rest=up[at+3:].lstrip(' #:-')
        d=''
        for c in rest:
            if c.isdigit(): d+=c
            else: break
        if d and int(d)==n: return True
        at=up.find('RFC',at+3)
    return False
def pages_of(text,n):
    pages=[[l for l in p.split('\n')] for p in text.split('\f')]
    # what is at the very top and foot of the pages, letters only
    from collections import Counter
    tops=Counter(); feet=Counter()
    def top_group(p):
        i=0
        while i<len(p) and not p[i]: i+=1
        j=i
        while j<len(p) and p[j] and j-i<4: j+=1
        return i,j
    def foot_group(p):
        j=len(p)
        while j>0 and not p[j-1]: j-=1
        i=j
        while i>0 and p[i-1] and j-i<3: i-=1
        return i,j
    for p in pages:
        i,j=top_group(p)
        for l in p[i:j]:
            k=key(l)
            if len(k)>=3: tops[k]+=1
        i,j=foot_group(p)
        for l in p[i:j]:
            k=key(l)
            if len(k)>=3: feet[k]+=1
    need=3
    out=[]
    for at,p in enumerate(pages):
        p=list(p)
        # foot
        cut=False
        for _ in range(3):
            i,j=foot_group(p)
            if i==j: break
            l=p[j-1]
            if len(pages)>1 and (pagemark(l) or (feet[key(l)]>=need and len(key(l))>=3) or (names_rfc(l,n) and l.strip()[-1:].isdigit() and len(l)>60) or roman(l) ):
                p=p[:j-1]; cut=True
            else: break
        if at>0:
            i,j=top_group(p)
            k=i; 
            named=any(names_rfc(l,n) for l in p[i:min(j,i+3)])
            while k<j:
                l=p[k]
                if names_rfc(l,n) or (tops[key(l)]>=need and len(key(l))>=3) or (named and k-i<3 and k==i) or pagemark(l): k+=1
                else: break
            # The last line of an old header is the title of the page's part.
            if named and i<k==j-1 and len(p[k].strip())<40 and p[k][-1] not in '.:,;' and not bullet(p[k]) and not numbered(p[k].strip()): k+=1
            p=p[k:]
        while p and not p[-1]: p.pop()
        while p and not p[0]: p.pop(0)
        out.append(p)
    return out
def roman(l):
    t=l.strip()
    return len(t)>=5 and t[0]=='-' and t[-1]=='-' and all(c in ' -0123456789ivxlc' for c in t)
ENDS='.:;?!)]'
GLUED=('section','(section','sections','appendix','(appendix','rfc','(rfc','table','figure','(table','(figure','step','doi','std','bcp')
def first_word(l):
    # Current files never break a line between "Section" and its number.
    w=l.split()
    if not w: return ''
    if len(w)>1 and w[0].lower() in GLUED: return w[0]+' '+w[1]
    return w[0]
def goes_on(a,b):
    """Whether the paragraph at the foot of one page runs on to the next."""
    if not a or not b: return False
    mark=bullet(a); ia=indent(a)
    if mark: ia=mark[1]
    if indent(b)!=ia or bullet(b) : return False
    if drawn(a) and drawn(b): return True
    c=b.strip()[0]
    if a[-1] in '.:?!': return False
    if c.islower(): return True
    return len(a)+1+len(first_word(b))>66
def join(pages):
    lines=[]
    for p in pages:
        if not p: continue
        if lines:
            prev=lines[-1]
            if not goes_on(prev,p[0]): lines.append('')
        lines+=p
    return lines
def bullet(l):
    """(mark, column the words start at) for a line that opens a list item."""
    i=indent(l); t=l[i:]
    if not t: return None
    for m in ('o','*','-','+','\u2022','--'):
        if t.startswith(m+' ') and len(t.strip())>len(m):
            w=len(m)
            while t[w:w+1]==' ': w+=1
            if w>8: return None
            return (m,i+w)
    # (1) 1) 1. a) (a) [12] with something after it
    e=t.find(' ')
    if e<2 or e>7: return None
    m=t[:e]
    core=m
    if m[0]=='(' and m[-1]==')': core=m[1:-1]
    elif m[-1] in ').': core=m[:-1]
    else: return None
    if not core: return None
    ok=(core.isdigit() and len(core)<=3) or (len(core)==1 and core.isalpha() and core.isascii()) or (len(core)<=4 and all(c in 'ivx' for c in core))
    if not ok: return None
    if m[-1]=='.' and core.isalpha() and core.isupper(): return None
    w=e
    while t[w:w+1]==' ': w+=1
    if w>8 : return None
    return (m,i+w)
def drawn(l):
    """A line with ink that no sentence has: rules, corners, arrows, bars."""
    t=l.strip()
    if not t: return False
    if t.count('|')>=2 or (t[0]=='|' ) or t[-1]=='|': return True
    for m in ('---','===','+-','-+','-->','<--','***','___','+=','=+','::=','~~~','- - -','. . .','###','<->','\\/','/\\','+  +'):
        if m in t: return True
    if any('\u2500'<=c<='\u257f' for c in t): return True
    letters=sum(c.isalnum() for c in t)
    if letters*5<len(t.replace(' ',''))*2 and len(t)>2: return True
    if t in ('|','v','V','^','/','\\','.',':'): return True
    return False
def hard(l):
    """Ink that is not a mark quoted in the middle of a sentence."""
    t=l.strip()
    return t[0] in '|+' or t[-1] in '|+' or wordy([t])<0.7
def gap(l,least=3):
    """Whether there is a run of spaces inside the words that lines something up."""
    b=bullet(l); t=l[b[1]:] if b else l.strip()
    at=0
    while True:
        at=t.find('  ',at)
        if at<0: return False
        e=at
        while t[e:e+1]==' ': e+=1
        run=e-at
        before=t[at-1] if at else ''
        if run>=least or (run==2 and before not in '.:;?!)"\',' and least<=2): return True
        at=e
def strict(l):
    t=l.strip()
    return bool(t) and (t[-1] in '{};\\' or t.startswith(('//','/*','# ','<?','</','%','$ ','C:','S:','>>>')))
def code(l):
    t=l.strip()
    if not t: return False
    if strict(l): return True
    if t.startswith('<') and t.endswith('>'): return True
    for m in (' = ','::=',' == ','();',' => ',' := ','&&','||',' =/ '):
        if m in t: return True
    return False
def filled(group,margin):
    """The share of line ends that are there because the next word did not fit."""
    if len(group)<2: return 1.0
    ok=0
    own=max(len(l) for l in group)
    limit=min(margin,own) if own>=margin-10 else margin
    for a,b in zip(group,group[1:]):
        if len(a)+1+len(first_word(b))>limit-3: ok+=1
    return ok/(len(group)-1)
def wordy(group):
    t=''.join(group).replace(' ','')
    if not t: return 0
    return sum(c.isalpha() or c in ',.\'"-' for c in t)/len(t)
def inky(group):
    """Whether the ink in these lines draws something, and is not just quoted."""
    ink=[l for at,l in enumerate(group) if drawn(l) and not (at and at==len(group)-1 and len(l.strip())<=6 and l[-1] in '.:,;')]
    return any(hard(l) for l in ink) or len(ink)*3>len(group)
def prose(group,doc):
    if inky(group): return False
    if sum(strict(l) for l in group)*2>=len(group) and len(group)>1: return False
    if len(group)>1 and all(' - ' in l for l in group): return False
    if len(group)>1 and sum(len(l.split()) for l in group)<3*len(group): return False
    least=6 if doc['justified'] else 3
    gaps=sum(gap(l,least) for l in group)
    if gaps*4>len(group): return False
    if len({indent(l) for l in group[1:]})>1: return False
    return filled(group,doc['margin'])>=0.6 and wordy(group)>=0.6
def split_groups(lines):
    out=[]; g=[]
    for l in lines:
        if l: g.append(l)
        elif g: out.append(g); g=[]
    if g: out.append(g)
    return out
def measure(groups):
    from collections import Counter
    ind=Counter(); lens=[]; gaps=0; full=0
    for g in groups:
        if len(g)<3 or any(drawn(l) for l in g): continue
        if len({indent(l) for l in g[1:]})>1: continue
        longs=[l for l in g if len(l)>=50]
        if len(longs)*2<len(g): continue
        for l in g[1:]: ind[indent(l)]+=1
        for l in longs: lens.append(len(l))
        body=[l for l in g[:-1] if len(l)>=50]
        if len(body)<2: continue
        full+=1
        if len({len(l) for l in body})==1 and any(gap(l,2) for l in body): gaps+=1
    lens.sort()
    margin=lens[len(lens)*9//10] if lens else 72
    # the body's own margin is the leftmost common one
    body=0
    if ind:
        most=max(ind.values())
        body=min(i for i,c in ind.items() if c*4>=most)
    return dict(margin=margin,body=body,justified=full>0 and gaps*2>full)
def title_words(l):
    """The heading's words without the leaders and page number of a contents line."""
    t=l.strip()
    while t and (t[-1].isdigit() or t[-1] in ' .'): 
        t2=t[:-1]
        t=t2
    return key(t)
def numbered(t):
    """How many parts a leading section number has: "4.2.1. Title" is 3."""
    e=t.find(' ')
    if e<0: return 0
    m=t[:e].rstrip('.')
    parts=m.split('.')
    if not all(parts): return 0
    if not all(p.isdigit() and len(p)<=3 for p in parts):
        if len(parts)>=1 and len(parts[0])==1 and parts[0].isupper() and all(p.isdigit() for p in parts[1:]) and (len(parts)>1 or t[e-1]=='.'):
            pass
        elif len(parts)==1 and t[e-1]=='.' and all(c in 'IVX' for c in m): pass
        elif len(parts)==1 and len(m)<=3 and m[:-1].isdigit() and m[-1].isupper(): return 2
        else: return 0
    f=t[e:].strip()[:1]
    if not f.isalpha() and f not in '"\'<' and not (len(parts)>1 and f in '(*[#;'): return 0
    return len(parts)
NAMED={'abstract','introduction','contents','tableofcontents','statusofthismemo','statusofmemo','copyrightnotice','acknowledgements','acknowledgments','acknowledgement','acknowledgment','references','normativereferences','informativereferences','authorsaddress','authorsaddresses','authoraddress','authoraddresses','contributors','index','securityconsiderations','ianaconsiderations','fullcopyrightstatement','intellectualproperty','abstractandintroduction','overview','summary','preface','background','conclusion','bibliography','editorsaddress','appendix','glossary','iesgnote','iabmembersatthetimeofapproval'}
def heading(g,doc):
    """The level of a group that is a heading, or 0."""
    under=False
    if len(g)==2 and set(g[1].strip())<=set('-=~') and len(g[1].strip())>=3:
        g=g[:1]; under=True
    if len(g)>2: return 0
    i=indent(g[0]); t=g[0].strip()
    if len(g)==2 and indent(g[1])<i: return 0
    if t[-1] in ',;:' : return 0
    if under: return 2 if not numbered(t) else min(numbered(t),3)
    if any(drawn(l) for l in g): return 0
    n=numbered(t)
    words=' '.join(l.strip() for l in g)
    if i>doc['body']+2 and not (n and i>=15 and len(g)==1 and gap_free(t)): return 0
    low=t.lower()
    if low.startswith('appendix') and len(words)<100 and t[-1]!='.' : return 1
    if leader(g[0]): return 0
    if not n and key(words) in NAMED: return 1
    if n and (len(g)==1 or indent(g[1])>i) and len(words)<140 and not gap(g[0],6):
        if words[-1]=='.' and len(words)>60: return 0
        if i>doc['body'] and i>0 and len(words)>60: return 0
        return min(n,3)
    if len(g)==1 and i<doc['body'] and len(t)<=70 and t[-1] not in '.' and not gap(t,3): return 2
    if len(g)==1 and doc['body']==0 and i==0 and len(t)<=50 and t[-1] not in '.,' and (t.isupper() or istitle(t)) and not code(t) and not gap(t,3): return 2
    return 0
SMALL={'of','the','and','in','to','a','an','for','on','with','or','by','from','as','vs','at'}
def istitle(t):
    ws=[w for w in t.split() if w[0].isalpha()]
    if not ws or len(ws)*2<len(t.split()): return False
    return all(w[0].isupper() or w in SMALL for w in ws)
def gap_free(t):
    b=t.split(' ',1)
    return '  ' not in b[1].strip()
def sentence(t):
    """A line that reads as words: it ends as a sentence does, or is nothing but words."""
    ws=t.split()
    if len(ws)>=4 and t[-1] in '.:?!,)' and wordy([t])>=0.7: return True
    if t[-1]=='.' and wordy([t])>=.8: return True
    if t[0]=='[' and ']' in t: return True
    if ':  ' in t and t[0].isupper() and wordy([t[:t.find(':')]])>=.9: return True
    if t.lower().startswith(('email:','uri:','phone:','fax:','url:')): return True
    if t.lower() in ('or','and','i.e.,','e.g.,','then','where','and:','or:','else'): return True
    good=0
    for w in ws:
        c=w.strip('.,:;?!()"\'')
        if c and all(x.isalpha() or x in '-\'/' for x in c) or c and all(x.isdigit() or x=='.' for x in c) or w[0]=='[' and ']' in w: good+=1
    return good==len(ws) and not (len(ws)==1 and not t.istitle() and t[-1]!=':') and not (':' in t[:-1] and not ':  ' in t and '-' in t[:t.find(':')])
def caption(g):
    if len(g)>3: return False
    t=g[0].strip()
    low=t.lower()
    for w in ('figure','table','fig.','fig','exhibit'):
        if low.startswith(w):
            r=t[len(w):].lstrip()
            if r[:1].isdigit() or (len(r)>1 and r[0].isupper() and (r[1] in '-.:' or r[1].isdigit())) : return indent(g[0])>=6 or len(t)<60 and len(g)==1
    return False
def aside(g):
    return len(g)>=1 and all(l.strip().startswith('|') for l in g) and not any(l.rstrip().endswith('|') and len(l.strip())>1 for l in g) and sum(l.strip().startswith('|  ') for l in g)*2>len(g) and wordy([l.strip()[1:] for l in g])>0.7 and not any(drawn(l.strip()[1:]) for l in g) and (len(g)>1)
def contents_at(groups,i):
    """How many groups after a "Table of Contents" heading are the table."""
    first=None
    for l in groups[i+1] if i+1<len(groups) else []:
        first=title_words(l)
        break
    if not first: return 0
    for j in range(i+1,min(len(groups),i+400)):
        if j==i+1: continue
        l=groups[j][0]
        if title_words(l)==first and not leader(l) and indent(l)<=indent(groups[i+1][0]): return j-i-1
    return 0
def leader(l):
    t=l.strip()
    return ('....' in t or '. . .' in t or gap(l,4)) and t[-1].isdigit()
def flow(g):
    return ' '.join(' '.join(l.split()) for l in g)
def unhyphen(g):
    """Lines of a paragraph as one line; a word broken after its own hyphen is closed up."""
    s=''
    for l in g:
        w=' '.join(l.split())
        if s.endswith('-') and len(s)>1 and s[-2].isalnum() and w[:1].isalnum(): s+=w
        elif s.endswith('/') and len(s)>1 and s[-2]!=' ': s+=w
        elif s: s+=' '+w
        else: s=w
    return s
def depth(i,doc):
    d=i-doc['body']
    return 0 if d<2 else min(1+(d-1)//4,4)
def classify(g,doc):
    out=[]
    h=heading(g,doc)
    if h: 
        return [('H%d'%h,unhyphen([l for l in g if set(l.strip())-set('-=~')]))]
    if caption(g): return [('CAP',flow(g))]
    if aside(g):
        inner=[l.strip()[1:] for l in g]
        return [('QUOTE',unhyphen(inner))]
    b=bullet(g[0])
    if b:
        # one item, or a run of them with no space between
        items=[]; base=indent(g[0])
        fine=True
        for l in g:
            bl=bullet(l)
            if bl and indent(l)<=base+1 and indent(l)>=base-1: items.append([l,[l[bl[1]:]],bl])
            elif indent(l)>base or not items: 
                items[-1][1].append(l)
            else: fine=False
        if fine:
            res=[]
            for l,ls,bl in items:
                body=ls
                ok=len(body)==1 or (len({indent(x) for x in body[1:]})==1 and filled([' '*bl[1]+body[0]]+body[1:],doc['margin'])>=0.5)
                least=6 if doc['justified'] else 3
                if inky(body) or any(gap(x,least) for x in body) or not ok:
                    res=None; break
                res.append(('ITEM%d'%max(1,depth(base,doc)),bl[0],unhyphen(body)))
            if res is not None and not (len(items)>1 and all(code(x[0]) for x in items)): return res
    if len(g)>1 and sum(leader(l) for l in g)*2>len(g): return [('TOCLINE',g)]
    if len(g)>1 and all(indent(l)>=doc['body']+13 for l in g) and len({indent(l) for l in g})>1 and not any(drawn(l) or gap(l,3) for l in g): return [('CENTRE',l.strip()) for l in g]
    if len(g)>=2:
        a=indent(g[0]); rest={indent(l) for l in g[1:]}
        if len(rest)==1:
            r=rest.pop()
            if r>a and r-a<=30:
                # a term and what it means: on the same line after a gap, or under it
                t=g[0].strip()
                col=r-a
                same=len(g[0])>r and g[0][r-1]==' ' and g[0][r]!=' ' and g[0][a:r].strip() and (col<4 or g[0][r-2]==' ')
                if not same and t[0]=='[' and ']' in t[:col]:
                    e=t.find(']')+1
                    if t[e:e+1]==' ' and filled(g,doc['margin'])>=0.5: return [('TERM%d'%depth(a,doc),t[:e]),('IN%d'%max(1,depth(r,doc)),unhyphen([t[e:]]+g[1:]))]
                if same and col>=3:
                    body=[' '*r+g[0][r:]]+g[1:]
                    term=g[0][a:r].strip()
                    if (prose(body,doc) or (t[0]=='[' and term[-1]==']' and not inky(body))) and '  ' not in term and not drawn(term): return [('TERM%d'%depth(a,doc),term),('IN%d'%max(1,depth(r,doc)),unhyphen(body))]
                if not code(g[0]) and prose(g[1:],doc) and (len(g)>2 or wordy(g[1:])>.8 and not code(g[1]) and ' ' in g[1].strip()) and not drawn(g[0]) and not gap(g[0],3):
                    if len(g[0])+1+len(first_word(g[1]))>doc['margin']-6: return [('IN%d'%depth(a,doc),unhyphen(g))]
                    return [('TERM%d'%depth(a,doc),t),('IN%d'%max(1,depth(r,doc)),unhyphen(g[1:]))]
    if len(g)==1:
        l=g[0]; i=indent(l); t=l.strip()
        if leader(l): return [('TOCLINE',g)]
        if drawn(l) or gap(l,3) : return [('FIX',g)]
        if code(l) and not (t[-1] in '.:' and len(t)>40): return [('FIX',g)]
        if i>=20 and i>doc['body']+12 and sentence(t): return [('CENTRE',t)]
        if i>=doc['body'] and not sentence(t): return [('FIX',g)]
        return [('IN%d'%depth(i,doc),flow(g))]
    if prose(g,doc) and not (all(code(l) for l in g)):
        i=indent(g[1])
        if abs(indent(g[0])-i)<=6: return [('IN%d'%depth(min(i,indent(g[0])),doc),unhyphen(g))]
    # Prose that ends its first line early, as a lead-in does.
    if any(drawn(l) or gap(l,6 if doc['justified'] else 3) or code(l) for l in g): return [('FIX',g)]
    if len({indent(l) for l in g})>2: return [('FIX',g)]
    if wordy(g)<0.75: return [('FIX',g)]
    return [('LINES%d'%depth(min(indent(l) for l in g),doc),g)]
HEAD_WORDS=('network working group','request for comments','rfc:','rfc ','internet engineering','category:','obsoletes:','updates:','issn','nic','std:','bcp:','fyi:','independent submission','internet architecture board','internet research task force','internet-draft')
def front(groups,doc,n):
    """The two-column block, then the centred title."""
    i=0; head=[]; title=[]
    while i<len(groups) and i<8:
        g=groups[i]
        low=[l.strip().lower() for l in g]
        if any(l.startswith(HEAD_WORDS) for l in low) and (any(gap(l,3) for l in g) or len(g)<=3) and len(g)<=16: head+=g; i+=1
        elif not title and head and all(gap(l,6) or indent(l)>40 for l in g) : head+=g; i+=1
        else: break
    while i<len(groups) and i<30:
        g=groups[i]
        mid=all(indent(l)>=max(8,doc['body']+4) for l in g)
        if mid and not any(drawn(l) and set(l.strip())-set('-=_*') for l in g) and not heading(g,doc) and len(g)<=6: title.append(g); i+=1
        else: break
    return head,title,i
def parse(text,n):
    text=clean(text)
    lines=join(pages_of(text,n))
    groups=split_groups(lines)
    doc=measure(groups)
    head,title,i=front(groups,doc,n)
    blocks=[('HEAD',head),('TITLE',title)]
    index=False
    while i<len(groups):
        g=groups[i]
        got=classify(g,doc)
        if got[0][0][0]=='H': index=key(got[0][1])=='index'
        elif index: blocks+=entries(g,doc); i+=1; continue
        if (len(got)==1 and key(' '.join(g)) in ('tableofcontents','contents')) or key(g[0]) in('tableofcontents',):
            if key(g[0])=='tableofcontents' and len(g)>1:
                groups.insert(i+1,g[1:])
                got=[('H1','Table of Contents')]
            skip=contents_at(groups,i)
            if skip:
                blocks.append(('TOC',skip)); i+=skip+1; continue
        blocks+=got; i+=1
    return doc,settle(blocks)
def entries(g,doc):
    out=[]
    for l in g:
        i=indent(l)
        if out and i>out[-1][1]+2 and i>out[-1][2]: out[-1][3]+=' '+' '.join(l.split())
        else: out.append(['',i,i,' '.join(l.split())])
    return [('IN%d'%max(1,min(4,1+(o[1]-doc['body'])//3)),o[3]) for o in out]
def settle(blocks):
    """Puts back together a drawing whose parts had space between them."""
    out=[]; last=None
    for b in blocks:
        if b[0]=='CENTRE':
            out.append(('CAP',b[1]) if out and out[-1][0] in('FIX','CAP') else b); continue
        if b[0]=='FIX' and out and out[-1][0]=='FIX' and len(out[-1][1])+1+len(b[1])<=46:
            out[-1]=('FIX',out[-1][1]+['']+b[1]); continue
        if b[0]=='TOCLINE':
            continue
        if b[0][0]=='H':
            if b==last: continue
            last=b
        out.append(b)
    done=[]
    for b in out:
        if b[0]=='CENTRE': b=('CAP',b[1])
        if b[0]!='FIX': done.append(b); continue
        rows=b[1]
        while len(rows)>46:
            cut=max([at for at in range(20,46) if not rows[at]] or [45])
            done.append(('FIX',rows[:cut])); rows=rows[cut:]
            while rows and not rows[0]: rows=rows[1:]
        done.append(('FIX',rows))
    return done
def dump(blocks):
    for b in blocks:
        if b[0]=='FIX':
            print('FIX %d x %d'%(max(map(len,b[1]))-min(indent(l) for l in b[1] if l),len(b[1])))
            for l in b[1]: print('    ##'+l)
        elif b[0].startswith('LINES'):
            print(b[0]); 
            for l in b[1]: print('    ::'+l)
        else: print(b[0],*[str(x)[:230] for x in b[1:]])
def score(text_path,xml_path,n):
    """Lines of artwork run together as prose, and prose kept as artwork."""
    import xml.etree.ElementTree as E
    norm=lambda l:' '.join(l.split())
    art={norm(l) for tag in('artwork','sourcecode') for a in E.parse(xml_path).getroot().iter(tag) for l in ''.join(a.itertext()).split('\n') if norm(l)}
    text=open(text_path,encoding='utf-8').read()
    _,blocks=parse(text,n)
    fixed=[l for b in blocks if b[0]=='FIX' for l in b[1] if norm(l)]
    kept={norm(l) for b in blocks if b[0]=='FIX' or b[0].startswith('LINES') for l in b[1]}
    flowed=[' '.join(map(str,b[1:])) for b in blocks if b[0]!='FIX' and b[0][:4] not in('LINE','HEAD','TITL','TOC')]
    printed={norm(l) for l in clean(text).split('\n')}
    lost=[a for a in art if a not in kept and len(a)>3 and a in printed and any(a in f for f in flowed)]
    extra=[l for l in fixed if norm(l) not in art and not drawn(l)]
    print(f'RFC {n}: {len(art)} lines of artwork, {len(lost)} run together; {len(fixed)} lines drawn, {len(extra)} of them prose')
    return lost,extra
if __name__=='__main__':
    if sys.argv[1]=='--score':
        score(sys.argv[2],sys.argv[3],int(sys.argv[4]))
    else:
        doc,blocks=parse(open(sys.argv[1],encoding='utf-8',errors='replace').read(),int(sys.argv[2]))
        print(doc); dump(blocks)
