"""Turn small capital runs in the RTF into capitals so LORD survives as text."""
import re,subprocess,collections,os
c=collections.Counter()
def fix(m):
    c[m.group(2).strip()]+=1
    return m.group(1)+m.group(2).upper()+'}'
for f in ('psalms1','psalms2','mp2','ep2','collect_contemp'):
    t=open(f'../dl/rtf/{f}.rtf','rb').read().decode('latin-1')
    t=re.sub(r'(\{(?:\\plain ?)?(?:\\[a-z]+-?\d* ?)*?\\scaps(?:\\[a-z]+-?\d*)*(?: |(?=\r|\n)))([^\\{}]*)\}',fix,t)
    print(f,c,len(re.findall(r'\\scaps',t)));c.clear()
    os.makedirs('caps',exist_ok=True)
    open(f'caps/{f}.rtf','wb').write(t.encode('latin-1'))
    subprocess.run(['textutil','-convert','txt','-encoding','UTF-8',f'caps/{f}.rtf','-output',f'caps/{f}.txt'],check=True)
