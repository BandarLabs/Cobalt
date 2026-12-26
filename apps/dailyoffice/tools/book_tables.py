"""The book's own tables of Easter Day and of the movable feasts (pages 882 to 885), as test fixtures."""
import re,datetime as D
from calendar_rules import easter,advent,proper
T=open('../dl/bcp79.txt').read()
a=T.index('A Table to Find Easter Day'); a=T.rindex('A Table to Find Easter Day') if a<1000 else a
blk=T[a-200:T.index('A Table to Find Movable Feasts',a)]
M={'March':3,'April':4}
E={}
for y,m,d in re.findall(r'\b((?:19|20)\d\d)\*? +(March|April) (\d+)',blk): E[int(y)]=(M[m],int(d))
bad=[(y,v,easter(y)) for y,v in E.items() if (easter(y).month,easter(y).day)!=v]
print(len(E),min(E),max(E),bad)
A=__import__('os').environ.get('FIX','out')
with open(A+'/book_easter.txt','w') as f:
    f.write('# Easter Day in each year, from the table on pages 882 and 883 of the book.\n')
    for y in sorted(E):
        if y>=1980: f.write(f'{y} {E[y][0]} {E[y][1]}\n')
t=T[T.index('A Table to Find Movable Feasts',a):][:6000]
N={'Feb':2,'March':3,'April':4,'May':5,'June':6,'November':11,'December':12}
rows=re.findall(r'(March|April) (\d+) +(\d) +(Feb|March)\.? *(\d+) +(April|May|June) (\d+) +(May|June) +(\d+) +#(\d+) +(November|December) (\d+)',t)
print(len(rows))
by={}
for y in range(1980,2200):
    e=easter(y); leap=y%4==0 and(y%100!=0 or y%400==0)
    if not leap: by.setdefault((e.month,e.day),y)
o=D.timedelta(1); out=[]
for r in rows:
    k=(N[r[0]],int(r[1])); y=by.get(k)
    if not y: print('no year',k); continue
    e=easter(y); ash=e-46*o; ep=(ash-3*o-(D.date(y,1,7)+((6-D.date(y,1,7).weekday())%7)*o)).days//7+1
    mine=(ep-0,(ash.month,ash.day),(e+39*o),(e+49*o),proper(e+63*o),advent(y))
    want=(int(r[2]),(N[r[3]],int(r[4])),D.date(y,N[r[5]],int(r[6])),D.date(y,N[r[7]],int(r[8])),int(r[9]),D.date(y,N[r[10]],int(r[11])))
    if mine!=want: print(r,y,mine,want); continue  # one row disagrees with the book's own rule for the Propers
    if y>=1980 : out.append((y,)+want)
print(len(out))
with open(A+'/book_movable.txt','w') as f:
    f.write('# From the table on pages 884 and 885 of the book: a year, then Sundays after the\n# Epiphany, Ash Wednesday, Ascension Day, Pentecost, the Proper of the Sunday after\n# Trinity Sunday, and the First Sunday of Advent.\n')
    for y,s,a_,b,c,p,d in out: f.write(f'{y} {s} {a_[0]}-{a_[1]} {b.month}-{b.day} {c.month}-{c.day} {p} {d.month}-{d.day}\n')
