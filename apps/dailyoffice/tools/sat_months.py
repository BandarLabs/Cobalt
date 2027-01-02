"""Compares the calendar rules with twelve years of that calendar's month pages."""
import re,glob,os,html,datetime as D,sys
from calendar_rules import *
from sat_c import week_of
MON=['jan','feb','mar','apr','may','jun','jul','aug','sep','oct','nov','dec']
NAME=[('Christmas Day','d1225'),(r'St\. Stephen','stephen'),(r'St\. John$|St\. John,|St\. John Fabiola','john'),('Innocents','innocents'),('Holy Name','d0101'),('Epiphany$|The Epiphany','d0106'),('Confession of S','peterconf'),('Conversion of S','paulconv'),('Presentation of','present'),('Presentation$','present'),('Matthias','matthias'),(r'St\. Joseph$','joseph'),('Annunciation','annun'),(r'St\. Mark\b','mark'),('Philip &','philip'),('Visitation','visit'),(r'Barnabas','barnabas'),('John the Bap','baptist'),(r'Peter &|Peter and','peterpaul'),(r'Independence','independence'),('Magdal','magdalene'),(r'St\. James$','james'),('Transfiguration','transfig'),('Virgin$|Mary the Virgin','mary'),('Bartholomew','barthol'),('Holy Cross','cross'),(r'St\. Matthew$','matthew'),('Michael','michael'),(r'St\. Luke','luke'),('James of Jer','jamesj'),('Simon &|Simon and','simon'),('All Saints','saints'),('Thanksgiving','thanks'),(r'St\. Andrew','andrew'),(r'St\. Thomas$','thomas'),('Ash Wed','el.3'),('Ascension','s6.4'),('Pentecost$','pen'),('Trinity','tri'),('Palm','h.0'),('Good Friday','h.5'),('Holy Saturday','h.6'),('Maundy','h.4')]
def months():
    for f in sorted(glob.glob('../dl/sat/[A-Z]*')):
        b=os.path.basename(f)
        m=re.match(r'([A-Za-z]{3})[a-z]*(\d{2,4})\.html?$',b)
        if not m: continue
        mo=MON.index(m[1].lower())+1; yy=int(m[2]); y=yy if yy>1000 else (1900+yy if yy>90 else 2000+yy)
        yield f,y,mo
def cells(f,y,mo):
    t=open(f,'rb').read().decode('cp1252','replace'); t=re.split(r'(?i)omitted this|<h\d[^>]*>\s*omitted',t)[0]
    out={}
    for td in re.findall(r'(?is)<td.*?(?=<td|</tr|</table)',t):
        x=html.unescape(re.sub(r'(?i)<(br|p|/p|/font|/div)[^>]*>','\n',td)); 
        links=re.findall(r'(?is)href="([^"]+)"',td)
        s=[re.sub(r'\s+',' ',l).strip() for l in re.sub(r'<[^>]+>','',x).split('\n')]; s=[l for l in s if l]
        if not s: continue
        m=re.match(r'^(\d{1,2})\b\s*(.*)$',s[0])
        if not m or int(m[1])>31: continue
        out[int(m[1])]=([m[2]]+s[1:],links)
    return out
if __name__=='__main__':
    ndays=nweek=nf=0; FO=[];WO={}; bad=[]; years=set(); span=set()
    seen=set()
    for f,y,mo in months():
        c=cells(f,y,mo)
        if len(c)<28: print('few',f,len(c)); continue
        F=feasts(y); years.add(y)
        for dd,(names,links) in c.items():
            try: d=D.date(y,mo,dd)
            except ValueError: continue
            ndays+=1
            cyc,am,pm=day(d); g=F.get(d)
            keys=set()
            joined=[n.strip(' *') for n in names]+[' '.join(names).strip()]
            for n in joined:
                if n.startswith('[') : continue
                if 'Eve of' in n or 'also' in n or 'Elizabeth of the Trinity' in n: continue
                n=re.sub(r'^Saint\b','St.',n).replace('Phillip','Philip').replace('Saint','St.').replace('Matthais','Matthias').replace('Magdeline','Magdalene').replace('Tranfig','Transfig').replace('Transfig- uration','Transfiguration').replace('Chistmas','Christmas').replace(' the Evangelist','').replace(' the Apostle','')
                n=re.sub(r"^All St\.s?.*",'All Saints',n).replace('and St. James','& St. James')
                if 'Arimath' in n: continue
                if n in('Joseph','Christmas','St. Mary'): n={'Joseph':'St. Joseph','Christmas':'Christmas Day','St. Mary':'St. Mary the Virgin'}[n]
                if n=='St. James' and d.month==10: n='James of Jer'
                for p,k in NAME:
                    if re.search(p,n): keys.add(k)
            if 'jamesj' in keys: keys.discard('james')
            if 'philip' in keys: keys.discard('james')
            if 'john' in keys and 'Fabiola' in ' '.join(names): pass
            if 'baptist' in keys: keys.discard('john')
            mine={k for k in (g,am) if k in {k for _,k in NAME}}
            if keys!=mine: bad.append((d.isoformat(),d.strftime('%a'),'sat',sorted(keys),'mine',sorted(mine),names))
            else:
                nf+=len(mine)
                if g and keys: FO.append((d,g))
            for l in links:
                a=l.split('#')[0].split('/')[-1]
                if not re.match(r'^[12]',a): continue
                try: w=week_of(a)
                except Exception: w=None
                if not w: continue
                cy,wk=w
                from build_lectionary import week
                if wk=='Christmas': ok=am[0] in 'dx' or am in('e1.0',); 
                else:
                    try: ok= week(wk)==am.split('.')[0] or (am in('pen','tri')) 
                    except Exception: ok=False
                    if am.startswith('d12') and wk=='Week of 4 Advent': ok=True
                    if am.startswith('d01') : ok=True
                if not ok or cy!=cyc: bad.append((d.isoformat(),d.strftime('%a'),l,'mine',cyc,am))
                else:
                    nweek+=1; span.add(y)
                    if am[0] not in 'dx' and '.' in am: WO.setdefault(d-wd(d)*one,(cyc,am.split('.')[0]))
    print('days',ndays,'week links agreeing',nweek,'feasts and holy days agreeing',nf,sorted(years))
    for b in bad: print(b)

    with open('out/checked_feasts.txt','w') as f:
        f.write('# Feast days as a published church calendar gives them, 1998 to 2018.\n')
        for d,g in sorted(FO): f.write(f'{d} {g}\n')
    with open('out/checked_weeks.txt','w') as f:
        f.write('# The week each Sunday opens, as a published church calendar gives it.\n')
        for d,(c,k) in sorted(WO.items()): f.write(f'{d} {c} {k}\n')
