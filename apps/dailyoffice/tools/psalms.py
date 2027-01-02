"""Reads the psalter out of the text of the book."""
import re,unicodedata,collections
D='../dl/'
raw=(open('caps/psalms1.txt').read()+'\n'+open('caps/psalms2.txt').read())
raw=unicodedata.normalize('NFKC',raw.replace('\u2028','\n'))
lines=raw.split('\n')
ps={};cur=None;v=None;odd=[]
exp=1
for ln in lines:
    s=ln.strip()
    if not s: continue
    m=re.match(r'^(\d{1,3})(\s+[A-Z\u03a6].*)?$',s)
    if m and int(m.group(1))==exp and '\t' not in s and (exp in (18,37,78,89,105,106,107,119))==(m.group(2) is None):
        # psalm heading if latin
        cur=exp;exp+=1;ps[cur]={'title':(m.group(2) or '').strip(),'v':{},'x':[]};v=None;continue
    m=re.match(r'^\s*(\d{1,3})\s*[\t ]\s*(\S.*)$',ln)
    if cur and m and int(m.group(1))==(v or 0)+1:
        v=int(m.group(1));ps[cur]['v'][v]=[re.sub(r'\s+',' ',m.group(2)).strip()];continue
    if cur is None or v is None:
        odd.append((cur,v,ln)); 
        if cur: ps[cur]['x'].append(s)
        continue
    if re.match(r'^\s*(Part I|(First|Second|Third|Fourth|Fifth|Sixth|Seventh|Eighth|Ninth|Tenth|Eleventh|Tw|Th).* Day: |Book |Psalm \d)',ln) or re.match(r'^(Aleph|Beth|Gimel|Daleth|He|Waw|Zayin|Heth|Teth|Yodh|Kaph|Lamedh|Mem|Nun|Samekh|Ayin|Pe|Sadhe|Qoph|Resh|Shin|Taw)\b',s):
        odd.append((cur,v,ln));continue
    t=re.sub(r'\s+',' ',s)
    if re.match(r'^\s*\t\s*\t',ln): ps[cur]['v'][v][-1]+=' '+t
    else: ps[cur]['v'][v].append(t)
if __name__=='__main__':
    print(len(ps),exp)
    for o in odd: print(o) if o[0] else 0
    print({k:len(p['v']) for k,p in ps.items()})
