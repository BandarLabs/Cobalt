"""The two year table as one line an office day: year, week, day, psalms, readings."""
import re
from vote import A, DAYS
SHORT={'Dec. 24':'d1224','Christmas Eve':'d1224e','Christmas Day':'d1225','First Sunday after Christmas':'x1','Dec. 29':'d1229','Dec. 30':'d1230','Dec. 31':'d1231','Eve of Holy Name':'d1231e','Holy Name':'d0101','Second Sunday after Christmas':'x2','Jan. 2':'d0102','Jan. 3':'d0103','Jan. 4':'d0104','Jan. 5':'d0105','Eve of Epiphany':'d0105e','Epiphany':'d0106','Jan. 7':'d0107','Jan. 8':'d0108','Jan. 9':'d0109','Jan. 10':'d0110','Jan. 11':'d0111','Jan. 12':'d0112','Eve of 1 Epiphany':'e1e','Ash Wednesday':'el.3','Palm Sunday':'h.0','Maundy Thursday':'h.4','Good Friday':'h.5','Holy Saturday':'h.6','Easter Day':'k.0','Eve of Ascension':'asce','Ascension Day':'s6.4','Eve of Pentecost':'pene','The Day of Pentecost':'pen','Eve of Trinity Sunday':'trie','Trinity Sunday':'tri'}
def week(w):
    if w.startswith('Proper '): return 'p'+w[7:]
    if w=='Holy Week': return 'h'
    if w=='Easter Week': return 'k'
    m=re.match(r'Week of (\d|Last) (\w+)',w); return {'Advent':'a','Epiphany':'e','Lent':'l','Easter':'s'}[m.group(2)]+m.group(1).replace('Last','l')
R={}
for (y,w,d),(ps,ls) in A.items():
    k=SHORT.get(d) or week(w)+'.'+str(DAYS.index(d))
    ps=[p.replace('&',',').replace(',|','|') for p in (ps+[''])[:2]]
    R[y,k]=[ps[0],ps[1],list(ls)]
for y in (1,2):
    R[y,'d0105e'][:2]=['','29,98']
log=[]
def fixl(y,k,i,a,b,why):
    assert R[y,k][2][i]==a,(y,k,R[y,k][2]); R[y,k][2][i]=b; log.append((y,k,a,b,why))
fixl(2,'a2.0',1,'1 Thess 5:1-12','2 Thess 1:5-12','three other printings')
fixl(2,'a4.0',0,'Gen 3:18-15','Gen 3:8-15','three other printings')
for y in (1,2): fixl(y,'d1225',2,'John 3:31-26','John 3:31-36','other printings')
assert R[2,'d1225'][1]=='110:1-1(6-7),132'; R[2,'d1225'][1]='110:1-5(6-7),132'; log.append((2,'d1225','110:1-1(6-7)','110:1-5(6-7)','year one and other printings'))
fixl(1,'l5.1',1,'Rom 9:19-23','Rom 9:19-33','three other printings')
fixl(1,'h.3',2,'John 12:27-26','John 12:27-36','other printings')
fixl(2,'s7.0',2,'Matt. Luke 10:17-24','Luke 10:17-24','stray word')
fixl(2,'e7.0',1,'2 Cor 5:11-21Mark10:35-45','2 Cor 5:11-21','ran together'); R[2,'e7.0'][2]=R[2,'e7.0'][2][:2]+['Mark 10:35-45']
R[2,'p10.1'][2]=[R[2,'p10.1'][2][0],'Rom 11:1-12','Matt 25:1-13']
fixl(1,'p13.0',1,'Rom 4:7-12','Rom 14:7-12','other printings')
fixl(1,'p15.3',0,'2 Sam 18:19-23','2 Sam 18:19-33','other printings')
fixl(1,'p15.6',0,'2 Sam 23:1-17,13-17','2 Sam 23:1-7,13-17','other printings')
fixl(2,'p16.4',0,'Job 6:1,7:1-21','Job 8:1-10,20-22','other printings; the printed one repeats the day before')
fixl(1,'p19.0',2,'John 11:45-47','John 11:45-57','other printings')
fixl(1,'p21.2',0,'2 Chr 29:1-3,','2 Chr 29:1-3,30:1(2-9)10-27','line turned over')
fixl(2,'p26.4',2,'Luke 14:18-30','Luke 13:18-30','other printings')
R[1,'l5.5'][2][2]='John 11:1-27'; R[1,'l5.6'][2][2]='John 11:28-44'
R[2,'p4.4'][2][2]='Matt 14:13-21'; R[2,'p20.6'][2]=R[2,'p20.6'][2][:3]; R[1,'p21.2'][2]=R[1,'p21.2'][2][:3]
assert R[1,'p21.6'][2][2]=='Matt:8:18-27'; R[1,'p21.6'][2][2]='Matt 8:18-27'
for k in R:
    R[k][2]=['Neh 1:1-11' if x=='Neh 1-1:11' else x for x in R[k][2]]
R[2,'a4.5'][2][2]='Luke 1:67-80'
R[1,'k.0'][2]=['am','Exod 12:1-14','John 1:1-18','pm','Isa 51:9-11','Luke 24:13-35']; R[2,'k.0'][2]=list(R[1,'k.0'][2])
for y,g in ((1,'Matt 21:12-17'),(2,'Luke 19:41-48')): 
    assert R[y,'h.0'][2]==['Zech 9:9-12','1 Tim 6:12-16','Zech 12:9-11,13:1,7-9',g]
    R[y,'h.0'][2]=['am','Zech 9:9-12','1 Tim 6:12-16','pm','Zech 12:9-11,13:1,7-9',g]
R[1,'h.5'][2]=['Wis 1:16-2:1,12-22','1 Pet 1:10-20','am','John 13:36-38','pm','John 19:38-42']
R[2,'h.5'][2]=['Lam 3:1-9,19-33','1 Pet 1:10-20','am','John 13:36-38','pm','John 19:38-42']
for y in (1,2): 
    o=R[y,'h.6'][2]; R[y,'h.6'][2]=[o[0],'am','Heb 4:1-16','pm','Rom 8:1-11']
R[1,'h.5'][2][0]='Wis 1:16-2:1,12-22'
BKS="Gen Exod Lev Num Deut Josh Judg Ruth 1_Sam 2_Sam 1_Kgs 2_Kgs 1_Chr 2_Chr Ezra Neh Esth Job Prov Eccl Song Isa Jer Lam Bar Ezek Dan Hos Joel Amos Obad Jonah Mic Nah Hab Zeph Hag Zech Mal 2_Esd Tob Jdt Wis Sir 1_Macc 2_Macc Sus Matt Mark Luke John Acts Rom 1_Cor 2_Cor Gal Eph Phil Col 1_Thess 2_Thess 1_Tim 2_Tim Titus Phlm Heb Jas 1_Pet 2_Pet 1_John 2_John 3_John Jude Rev".replace('_','~').split()
BKS=[b.replace('~',' ') for b in BKS]
CIT=re.compile(r'^('+'|'.join(sorted(map(re.escape,BKS),key=len,reverse=True))+r') ([\d(][\d:,\-()a-c]*)$')
# Holy days, from the table at the end of the lectionary: key, am psalms, pm psalms, readings.
HOLY='''andrew|34|96,100|Isa 49:1-6;1 Cor 4:1-16|Isa 55:1-5;John 1:35-42
thomas|23,121|27|Job 42:1-6;1 Pet 1:3-9|Isa 43:8-13;John 14:1-7
stephen|28,30|118|2 Chr 24:17-22;Acts 6:1-7|Wis 4:7-15;Acts 7:59-8:8
john|97,98|145|Prov 8:22-30;John 13:20-35|Isa 44:1-8;1 John 5:1-12
innocents|2,26|19,126|Isa 49:13-23;Matt 18:1-14|Isa 54:1-13;Mark 10:13-16
peterconf|66,67|118|Ezek 3:4-11;Acts 10:34-44|Ezek 34:11-16;John 21:15-22
paulconv|19|119:89-112|Isa 45:18-25;Phil 3:4b-11|Sir 39:1-10;Acts 9:1-22
present|42,43|48,87|1 Sam 2:1-10;John 8:31-36|Hag 2:1-9;1 John 3:1-8|113,122|1 Sam 1:20-28a;Rom 8:14-21
matthias|80|33|1 Sam 16:1-13;1 John 2:18-25|1 Sam 12:1-5;Acts 20:17-35
joseph|132|34|Isa 63:7-16;Matt 1:18-25|2 Chr 6:12-17;Eph 3:14-21
annun|85,87|110:1-5(6-7),132|Isa 52:7-12;Heb 2:5-10|Wis 9:1-12;John 1:9-14|8,138|Gen 3:1-15;Rom 5:12-21
mark|145|67,96|Sir 2:1-11;Acts 12:25-13:3|Isa 62:6-12;2 Tim 4:1-11
philip|119:137-160|139|Job 23:1-12;John 1:43-51|Prov 4:7-18;John 12:20-26
visit|72|146,147|1 Sam 1:1-20;Heb 3:1-6|Zech 2:10-13;John 3:25-30|132|Isa 11:1-10;Heb 2:11-18
barnabas|15,67|19,146|Sir 31:3-11;Acts 4:32-37|Job 29:1-16;Acts 9:26-31
baptist|82,98|80|Mal 3:1-5;John 3:22-30|Mal 4:1-6;Matt 11:2-19|103|Sir 48:1-11;Luke 1:5-23
peterpaul|66|97,138|Ezek 2:1-7;Acts 11:1-18|Isa 49:1-6;Gal 2:1-9
independence|33|107:1-32|Sir 10:1-8,12-18;Jas 5:7-10|Mic 4:1-5;Rev 21:1-7
magdalene|116|30,149|Zeph 3:14-20;Mark 15:47-16:7|Exod 15:19-21;2 Cor 1:3-7
james|34|33|Jer 16:14-21;Mark 1:14-20|Jer 26:1-15;Matt 10:16-32
transfig|2,24|72|Exod 24:12-18;2 Cor 4:1-6|Dan 7:9-10,13-14;John 12:27-36a|84|1 Kgs 19:1-12;2 Cor 3:1-9,18
mary|113,115|45|1 Sam 2:1-10;John 2:1-12|Jer 31:1-14;John 19:23-27
barthol|86|15,67|Gen 28:10-17;John 1:43-51|Isa 66:1-2,18-23;1 Pet 5:1-11
cross|66|118|Num 21:4-9;John 3:11-17|Gen 3:1-15;1 Pet 3:17-22|46,87|1 Kgs 8:22-30;Eph 2:11-22
matthew|119:41-64|19,112|Isa 8:11-20;Rom 10:1-15|Job 28:12-28;Matt 13:44-52
michael|8,148|34,150|Job 38:1-7;Heb 1:1-14|Dan 12:1-3;Mark 13:21-27
luke|103|67,96|Ezek 47:1-12;Luke 1:1-4|Isa 52:7-10;Acts 1:1-8
jamesj|119:145-168|122,125|Jer 11:18-23;Matt 10:16-22|Isa 65:17-25;Heb 12:12-24
simon|66|116,117|Isa 28:9-16;Eph 4:1-16|Isa 4:2-6;John 14:15-31
saints|111,112|148,150|2 Esd 2:42-47;Heb 11:32-12:2|Wis 5:1-5,14-16;Rev 21:1-4,22-22:5|34|Wis 3:1-9;Rev 19:1,4-10
thanks|147|145|Deut 26:1-11;John 6:26-35|Joel 2:21-27;1 Thess 5:12-24'''
# The 2007 printing and two transcriptions have these; the text behind this table repeats
# the pair from an earlier week.
for y in (1,2):
    for k,i,a,b in (('p20.4',0,'[83]|146,147','[83]|116,117'),('p25.4',1,'[59,60]|33','[59,60]|103')):
        assert R[y,k][i]==a,R[y,k]; R[y,k][i]=b; log.append((y,k,a,b,'the 2007 printing and two others'))
def lines():
    out=[]
    for (y,k),(a,b,l) in R.items():
        out.append(f"{y}\t{k}\t{a}\t{b}\t{';'.join(l)}")
    for h in HOLY.split('\n'):
        f=h.split('|'); out.append('\t'.join(['0',f[0],f[1],f[2],'am;'+f[3]+';pm;'+f[4]]))
        if len(f)>5: out.append('\t'.join(['0',f[0]+'e','',f[5],f[6]]))
    return out
if __name__=='__main__':
    L=lines(); bad=0
    for l in L:
        y,k,a,b,r=l.split('\t')
        n=[x for x in r.split(';') if x not in('am','pm')]
        for x in n:
            if not CIT.match(x): print('CIT',l); bad+=1
        eve=k.endswith('e') and not k.endswith('ee')
        for p in (a,b):
            if p and not re.fullmatch(r'\[?\d+\]?(:[\d\-()]+)?([,|]\[?\d+\]?(:[\d\-()]+)?)*|.*\[59,60\].*',p): print('PS',l); bad+=1
        if y!='0' and len(n) not in ((2,) if eve or k in('asce','pene','trie','e1e') else (3,4)): print('N',l)
        if not a and not (eve or k in('asce','pene','trie','e1e')): print('NOAM',l)
        if not b and k not in('d1224','d1231','d0105','d0112','s6.3','s7.6'): print('NOPM',l)
    open('out/lectionary.txt','w').write('\n'.join(L)+'\n'); print(len(L),bad)
    for x in log: print(x)
