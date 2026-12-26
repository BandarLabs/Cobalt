"""Every line of the office text must stand, word for word, in the second transcription."""
import re,unicodedata
pdf=unicodedata.normalize('NFKC',open('../dl/bcp79.txt').read())
pdf=re.sub(r'\n=====\d+\n[^\n]*(Rite Two|Prayer II|Morning Prayer|Evening Prayer|Canticles)[^\n]*','',pdf)
pdf=re.sub(r'\n=====\d+(?=\n)','',pdf)
N=lambda s:' '.join(re.findall(r"\w+|[^\w\s]",s.replace("'",'’').replace('“','"').replace('”','"').replace("`",'')))
P=N(pdf); PW=re.sub(r' +',' ',re.sub(r'[^\w ]','',P))
bad=0
for f in ('out/office.txt','out/canticles.txt'):
    key='';buf=[]
    for ln in open(f).read().split('\n')+['@end']:
        if ln.startswith('@'): key=ln;continue
        if not ln.strip(): continue
        for x in re.split(r'\t|\|',ln.lstrip('#!')):
            x=x.strip().rstrip('*').strip()
            if not x or x in('V.','R.'): continue
            n=N(x)
            if n in P: continue
            w=re.sub(r' +',' ',re.sub(r'[^\w ]','',n)).strip()
            print('PUNCT' if w in PW else 'WORDS',key,'|',x); bad+=1
print(bad)
