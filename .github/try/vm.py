import json,socket,sys,time
from PIL import Image
s=socket.socket(socket.AF_UNIX); s.connect('/tmp/vm/qmp'); f=s.makefile('rw')
def q(c,**a):
    f.write(json.dumps({'execute':c,'arguments':a})+'\n'); f.flush()
    while True:
        r=json.loads(f.readline())
        if 'return' in r or 'error' in r: return r
f.readline(); q('qmp_capabilities')
def ev(*e): q('input-send-event',events=list(e))
def pt(x,y): ev(*[{'type':'abs','data':{'axis':a,'value':v}} for a,v in (('x',x*32767//1280),('y',y*32767//800))]); time.sleep(.15)
def btn(b,d): ev({'type':'btn','data':{'button':b,'down':d}}); time.sleep(.05)
def click(x,y,b='left',n=1):
    pt(x,y)
    for _ in range(n): btn(b,True); btn(b,False)
M={':':['shift','semicolon'],'>':['shift','dot'],'|':['shift','backslash'],'~':['shift','grave_accent'],' ':'spc','/':'slash','.':'dot','-':'minus',';':'semicolon','*':['shift','8'],'\n':'ret'}
def key(k): q('send-key',keys=[{'type':'qcode','data':x} for x in (k if isinstance(k,list) else [k])]); time.sleep(.12)
def typ(t):
    for c in t: key(M.get(c,['shift',c.lower()] if c.isupper() else c))
def shot(n): q('screendump',filename='/tmp/vm/s.ppm'); time.sleep(.5); Image.open('/tmp/vm/s.ppm').save(f'/tmp/vm/{n}.png')
for a in sys.argv[1:]:
    c,_,r=a.partition(' ')
    if c in('click','right','dbl'): x,y=map(int,r.split()); click(x,y,'right' if c=='right' else 'left',2 if c=='dbl' else 1)
    elif c=='key': key(r.split('-') if len(r)>1 and '-' in r else r)
    elif c=='type': typ(r+'\n')
    elif c=='wait': time.sleep(float(r))
    elif c=='shot': shot(r)
