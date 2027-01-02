"""Turns a saved web page into plain lines, a table row to a line."""
import re,html,sys
def h2t(p):
    t=open(p,'rb').read()
    try: t=t.decode('utf-8')
    except: t=t.decode('cp1252','replace')
    t=re.sub(r'(?is)<(style|script).*?</\1>',' ',t)
    t=re.sub(r'\s+',' ',t)
    t=re.sub(r'(?i)<(br|/p|/tr|p|/h\d|h\d|tr|li|hr)\b[^>]*>','\n',t); t=re.sub(r'(?i)</t[dh]>',' \t ',t)
    t=html.unescape(re.sub(r'<[^>]+>','',t)).replace('\xa0',' ')
    return '\n'.join(re.sub(r'[ ]+',' ',l).strip() for l in t.split('\n') if l.strip())
if __name__=='__main__': print(h2t(sys.argv[1]))
