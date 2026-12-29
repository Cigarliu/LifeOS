"""Build fixtures and vector styles. Only action replay and rendering ship."""
import os, sys, base64, json, shutil, subprocess, struct, re, io, hashlib
from pathlib import Path
from playwright.sync_api import sync_playwright
from PIL import Image, ImageDraw
app = Path('../../app')
out = Path('stage')
gen = Path('generated')
out.mkdir(exist_ok=True)
gen.mkdir(exist_ok=True)
def src(file):
    return Path(file).read_text('utf-8')
def write(f,s):
    f.write_bytes(s.encode('utf8'))
def swap(s,needle,new):
    assert s.count(needle)==1,needle
    return s.replace(needle,new)
ui=src(os.environ.get('UI45',app/'ui/index.html'))
assert 'hot0' in ui or 'keyRows()' in ui
decode=src('../bench/native/decode.cpp')
# Keep the production MFT setup/drain/stream checks. Intercept only the
# successful NV12 output before its staging copy. Nothing in app/ is modified.
write(gen/'decode.inc',swap(decode,'        ComPtr<ID3D11Device> owner;', '''        if (labSurface(tex.Get(),index)) {output="DXGI NV12 to D3D11";return S_OK;}
        ComPtr<ID3D11Device> owner;'''))
native=src(app/'src/native.rs')
write(gen/'transfer.rs', native[native.index('pub fn image('):native.index('#[cfg(test)]',native.index('pub fn image('))])
body=swap(ui,'const bridge=window.chrome.webview;',src('harness.js'))
body=swap(body,'d.toDateString()===new Date().toDateString()', 'false')
body=swap(body,'</script>',src('actions.js')+'\n</script>')
write(out/'a.html',body)
# B presents translucent HTML chrome over the DComp root. No canvas video.
plane=swap(body,'</style>','''
html,body,#shell,#shell.enlarge,#stage .canvasBox,#hits .canvasBox,.canvasBox img{background:transparent!important}
.wash,.canvasBox img{visibility:hidden!important}
body:has(#help:not([hidden])) #shell{filter:blur(18px) saturate(1.04)}
body #help{backdrop-filter:none}
#stage .canvasBox,.hit .canvasBox{background:transparent!important;box-shadow:none!important}
</style>''')
plane=swap(plane,"im.src='data:image/jpeg;base64,'+data.image;",'''im.src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";''')
plane=swap(plane,'const originMs=', 'window.composed=true;const originMs=')
write(out/'b.html',plane)
qa=src(app/'qa/fixture.js')
art=qa[qa.index(" const history="):qa.index(" const images=")]
# Single-source generation of the vector components. Stage video slots are
# empty geometry. The timeline, time, toggles and seek positions are live.
steps=[
 ('tab','secondary'),('tab','dual'),('next2','-'),('prev2','-'),
 ('fav','star'),('fav','-'),('speed','-'),('in','zoom'),('out','-'),
 ('slide','drag',20),('wheel','-',-1),('wheel','-',1),('seek','-',600),
 ('dbl','-'),('dbl','enlarged'),('esc','-'),('when','calendar'),('esc','-'),
 ('more','menu'),('keys','keys'),('esc','-'),('more','-'),('prefs','settings'),
 ('backend','picker'),('esc','-'),('hot0','hotkey'),('repeat','-'),('esc','-'),
 ('login','-'),('login','-'),('indexing','-'),('indexing','-'),('days','days'),('selectday','warning'),('esc','-'),
 ('search','search'),('filter','filter'),('result','result'),('seek','-',600),
 ('tab','-'),('tab','-'),('ocrtext','text'),('esc','-'),
 ('screens','screens'),('view','-',0),('when','-'),('jumptime','jump'),
 ('seek','-',600),('search','-'),('code','code'),('result','-'),('seek','-',600),
 ('more','-'),('prefs','-'),('gib','gib'),('picknext','-'),('hot0','-'),('bind','-'),
 ('hot1','-'),('bind','conflict'),('hot0','-'),('chord','-',186),
 ('hot1','-'),('chord','-',107),('hot0','-'),('chord','-',37),
 ('hot1','-'),('chord','-',123),('chord','-',8),
 ('resetKey0','-'),('resetKey1','-'),('dismissNotice','-'),('esc','-'),
 ('search','-'),('typed','typed'),('result','-'),('seek','-',600),('backtab','-')]
# End with consent UI after the performance run. No real preferences or grants.
end=[('welcome','welcome'),('wgc','compatible')]
def video(img,m,ext):
    if os.name=='nt':
        import imageio_ffmpeg
        ff=imageio_ffmpeg.get_ffmpeg_exe()
    else: ff='ffmpeg'
    x='x265' if ext=='hevc' else 'x264'
    cfg='aud=1:keyint=30:min-keyint=30:scenecut=0:bframes=0:repeat-headers=1'
    if x=='x265':cfg+=':pools=2:frame-threads=2:log-level=error'
    path=gen/f'{m}.{ext}'
    proc=subprocess.Popen([ff,'-loglevel','error','-y','-f','rawvideo','-pix_fmt','rgb24','-s','1920x1080','-r','30','-i','-','-an','-pix_fmt','yuv420p','-vcodec','lib'+x,'-preset','ultrafast','-crf','16','-'+x+'-params',cfg,'-f',ext,str(path)],stdin=subprocess.PIPE)
    for i in range(60):
        a=img.copy()
        d=ImageDraw.Draw(a)
        x0=442+int((i*19+m*213)%1000)
        d.polygon([(x0,370),(x0+7,402),(x0+13,391),(x0+25,386)],fill='#fff',outline='#121526',width=2)
        # 9-cell sync/lane/frame/parity strip. The report checks what actually rendered.
        bits=[1,m]+[(i>>j)&1 for j in range(6)]+[0]
        for j,bit in enumerate(bits):
            d.rectangle((735+j*50,957,784+j*50,999),fill='white' if bit else 'black')
        proc.stdin.write(a.tobytes())
    proc.stdin.close()
    assert proc.wait()==0
    data=path.read_bytes()
    marks=[m.start() for m in re.finditer(b'\x00\x00\x00\x01'+(b'\x46\x01' if ext=='hevc' else b'\x09'),data)]
    assert len(marks)==60,(len(marks),ext)
    marks[0]=0; marks.append(len(data))
    with (out/f'{m}.{ext}').open('wb') as f:
        for a,b in zip(marks,marks[1:]):
            pkt=data[a:b];f.write(struct.pack('<I',len(pkt)));f.write(pkt)
    print('fixture',m,ext,len(data))
with sync_playwright() as p:
    b=p.chromium.launch(**({'channel':'msedge'} if os.name=='nt' else {'executable_path':'/tmp/chromium'}),args=['--no-sandbox','--disable-gpu','--disable-dev-shm-usage'])
    page=b.new_page(viewport={'width':1440,'height':900})
    errs=[]
    page.on('pageerror',lambda e:errs.append(str(e)))
    page.on('console',lambda m:print(m.text[:120]) if m.type=='error' else None)
    page.set_default_timeout(6000)
    page.evaluate("()=>{window.designMode=true;"+art+"window.sampleFrames=[surface(0),surface(1)]}")
    if '--styles' not in sys.argv:
        for m,memo in enumerate(page.evaluate('window.sampleFrames')):
            img=Image.open(io.BytesIO(base64.b64decode(memo))).convert('RGB').resize((1920,1080))
            for ext in ['h264','hevc']: video(img,m,ext)
    page.set_content(body)
    page.evaluate(src('vectors.js'))
    page.add_style_tag(content='*{transition:none!important;animation:none!important}')
    page.wait_for_timeout(120)
    def wait():
        page.evaluate('async()=>{await lab.settle()}')
        if errs:raise RuntimeError(errs)
    wait()
    assets={}
    def widget(n,sel,skip='noscript'):
        v=page.evaluate('p=>window.primitives(...p)',[sel,skip])
        assert v.strip(),n
        assets[n]=v
    def op(name,n=0):
        page.evaluate('p=>lab.operate(...p)',[name,n]);wait()
    def sig():return page.evaluate('lab.signature()')
    widget('controls','.controls','#star,#play')
    widget('play','#play')
    widget('star','#star')
    op('fav');widget('marked','#star');op('fav')
    page.evaluate("$('play').innerHTML=symbol('pause',22)")
    widget('pause','#play')
    page.evaluate('stop()')
    for i in range(3):
        widget('head'+str(i),'header')
        widget('video'+str(i),'#stage .canvasBox')
        if i==2:
            for j in range(6):
                op('seek',j*100)
                widget('labels'+str(j),'#label0,#label1')
            op('seek',600)
        op('screens');widget('screens'+str(i),'#popup');op('esc')
        op('tab')
    cases=['init 0 single '+sig()]
    for part,seq in enumerate((steps,end)):
        if part: cases.append('perf 0 - '+sig())
        for name,shot,*n in seq:
            arg=n[0] if n else 0
            op(name,arg)
            cases.append(f'{name} {arg} {shot} '+sig())
            print(cases[-1])
            if shot in ['calendar','menu']:widget(shot,'#popup')
            if shot in ['keys','text','settings','hotkey','warning']:widget(shot,'#help')
            if shot in ['picker','days','gib']:widget(shot,'#choice')
            if shot in ['search','filter']:widget(shot,'header,#results')
            if shot=='typed':
                # Name queries and empty results use the same layout as the shipping UI.
                for key in ['code','msedge','notepad','explorer','photos','wechat','none']:
                    if key!='code':
                        page.evaluate("k=>{query.value=k;results()}",key)
                        if key!='none':wait()
                    widget('typed/'+key,'header,#results')
                page.evaluate("()=>{query.value='code';results()}");wait()
            if shot=='code':
                for k in ['code','wechat','explorer','photos','notepad']:
                    if k!='code':
                        page.evaluate("k=>{selectedApp='app/'+k;appStrip();results()}",k)
                        wait()
                    widget('app/'+k,'header,#results')
                op('code')
            if shot in ['welcome','compatible']:widget(shot,'#welcome')
            if shot=='enlarged':widget('large','#stage .canvasBox')
            if name=='picknext':widget('expanded','#help')
            if name=='resetKey1':widget('saved','#toast')
            if shot=='conflict':
                assert '不能使用同一' in page.locator('#toast').inner_text()
                widget('duplicate','#toast')
            if name=='chord' and arg==123:widget('reserved','#toast')
            if shot=='settings':
                for k,j in [('hot1','hotkey1'),('gib','gib')]:
                    op(k);widget(j,'#choice' if j=='gib' else '#help');op('esc')
    b.close()
    write(out/'ui.vec',''.join('@ '+k+'\n'+v for k,v in assets.items()))
    write(out/'actions.txt','\n'.join(cases)+'\n')
    assert not errs
# Hash the exact lab inputs into the executable and verify before executing.
names=['ui.vec','a.html','b.html','actions.txt','0.h264','1.h264','0.hevc','1.hevc']
if all((out/n).exists() for n in names):
    write(gen/'inputs.rs','&['+','.join('("'+n+'",'+str(list(hashlib.sha256((out/n).read_bytes()).digest()))+')' for n in names)+']')
