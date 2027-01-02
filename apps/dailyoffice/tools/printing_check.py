"""Compares every line of the lectionary with the text of the publisher's 2007 printing.

`dl/printing.txt` is the text of pages 936 to 1000, each page opened by `=====number`.
Prints each citation that differs, for somebody to settle against the page itself.
"""
import re
NAMES={'isaiah':'isa','micah':'mic','samuel':'sam','kings':'kgs','kngs':'kgs','ecclus':'sir','ecclesiasticus':'sir','eccles':'eccl','wisdom':'wis','joshua':'josh','judges':'judg','james':'jas','philemon':'phlm','philem':'phlm','peter':'pet','chron':'chr','nehemiah':'neh','esther':'esth','deuteronomy':'deut','numbers':'num','proverbs':'prov','exodus':'exod','genesis':'gen','jeremiah':'jer','baruch':'bar','daniel':'dan','ezekiel':'ezek','zephaniah':'zeph','habakkuk':'hab','malachi':'mal','haggai':'hag','obadiah':'obad','lamentations':'lam','ephesians':'eph','colossians':'col','galatians':'gal','hebrews':'heb','romans':'rom','matthew':'matt','revelation':'rev','corinthians':'cor','thessalonians':'thess','timothy':'tim','maccabees':'macc','zechariah':'zech','zechariab':'zech','philippians':'phil','sirach':'sir','esdras':'esd','leviticus':'lev','hosea':'hos'}
DAYS=['Sunday','Monday','Tuesday','Wednesday','Thursday','Friday','Saturday']
NAMED={'Dec. 24':'d1224','Christmas Eve':'d1224e','Christmas Day':'d1225','First Sunday after Christmas':'x1','Dec. 29':'d1229','Dec. 30':'d1230','Dec. 31':'d1231','Eve of Holy Name':'d1231e','Holy Name':'d0101','Second Sunday after Christmas':'x2','Eve of Epiphany':'d0105e','Epiphany':'d0106','Eve of 1 Epiphany':'e1e','Ash Wednesday':'el.3','Palm Sunday':'h.0','Maundy Thursday':'h.4','Good Friday':'h.5','Holy Saturday':'h.6','Easter Day':'k.0','Eve of Ascension':'asce','Ascension Day':'s6.4','Eve of Pentecost':'pene','The Day of Pentecost':'pen','Eve of Trinity Sunday':'trie','Trinity Sunday':'tri'}
def tidy(text):
    text=re.sub(r'[–—-]+','-',text.lower()).replace('*','').replace(';',',').replace('&',',').replace(' or ','|')
    text=re.sub(r'[a-z]{3,}',lambda m:NAMES.get(m[0],m[0]),text)
    return re.sub(r'[\s.]+','',text).strip(',-').replace(',|','|')
def week(line):
    m=re.search(r'Proper (\d+)',line)
    if m: return 'p'+m[1]
    m=re.search(r'Week of (\d|Last) (Advent|Epiphany|Lent|Easter)',line)
    if m: return {'Advent':'a','Epiphany':'e','Lent':'l','Easter':'s'}[m[2]]+m[1].replace('Last','l')
    return {'Holy Week':'h','Easter Week':'k'}.get(line.strip())
if __name__=='__main__':
    table={}
    for line in open('out/lectionary.txt').read().splitlines():
        y,k,a,b,r=line.split('\t'); table[y,k]=[a,b,[x for x in r.split(';') if x not in('am','pm')]]
    year=now=None; seen=set(); same=0; rows=open('dl/printing.txt').read().splitlines()
    for i,line in enumerate(rows):
        m=re.fullmatch(r'=====(\d+)',line)
        if m: page=int(m[1]); year='1' if page%2==0 else '2'; continue
        if page>995: break
        if week(line) and '      &' not in line: now=week(line); continue
        if '&  ' not in line: continue
        m=re.match(r'^((?:'+'|'.join(sorted(map(re.escape,NAMED),key=len,reverse=True))+r'|Jan\. \d+|'+'|'.join(DAYS)+r'))[ *]*(.*)$',line)
        if not m: print('?',page,line); continue
        name=m[1]; j=re.fullmatch(r'Jan\. (\d+)',name)
        key=NAMED.get(name) or (f'd01{int(j[1]):02d}' if j else f'{now}.{DAYS.index(name)}')
        psalms=[tidy(x) for x in re.split(r'\s+&\s{3,}',m[2])]
        body=[]
        for more in rows[i+1:i+5]:
            if '&  ' in more or week(more) or re.match(r'=====|\d+ +Daily|Daily Office|\*',more): break
            body+=[tidy(x) for x in re.split(r'\s{3,}',more.strip()) if x.strip()]
        want=table[year,key]; seen.add((year,key))
        for a,b in [*zip(psalms,map(tidy,want[:2])),*zip(body,map(tidy,want[2]))]:
            if a==b: same+=1
            else: print(page,key,'printed',a,'| table',b)
        if len(body)!=len(want[2]): print(page,key,'printed',body,'| table',want[2])
    print('same',same,'not seen',sorted(k for k in table if k not in seen and k[0]!='0'))
