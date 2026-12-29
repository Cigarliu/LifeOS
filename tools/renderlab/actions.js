const waitMs=n=>new Promise(r=>setTimeout(r,n)), rafLab=()=>new Promise(requestAnimationFrame);
function keyLab(key,opts={}){
 document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key,...opts,bubbles:true,cancelable:true}))
}
function signature(){
 let panel=(!welcome.hidden?'welcome':pickerHost?.id|| (watchKey>=0?'hot':inSettings()?'settings':!$('help').hidden?'help':popupType||(searching?(selectedApp?'filter':'search'):'-')));
 return [screen,Math.round(pos-originMs/1000),zoom,+$('shell').classList.contains('enlarge'),+(markIndex()>=0),rate,panel,+labLogin,+state.ocr,Number($('days')?.value||7),searching?document.querySelectorAll('.hit').length:0,globalKeys.join('/'),state.backend,Number($('gib')?.value||2)].join(',')
}
function boxes(){
 return [...document.querySelectorAll('.canvasBox>img')].filter(i=>i.offsetWidth).map(im=>{
  const el=im.parentElement, r=el.getBoundingClientRect();
  return [el.dataset.monitor,Math.floor((+el.dataset.at-originMs)/2000),!!el.closest('.hit,#inspect')?1:0,r.x,r.y,r.width,r.height,parseFloat(getComputedStyle(el).borderTopLeftRadius)].join(' ')
 }).join(' ')
}
function layers(){
 return [+$('help').hidden,boxes()].join(' ')
}
async function settle(){
 const until=performance.now()+14000;
 const outstanding=()=>searching
    ? !$('hits')?.querySelector('.hit') || !!$('hits').querySelector('.canvasBox:not(:has(img))')
    : [...document.querySelectorAll('#stage .canvasBox')].some(e=>e.offsetWidth&&!e.querySelector('img'));
 for(let i=0;i<1||busy||pending.size||(!playing&&raf)||welcome.hidden&&outstanding();i++){
   if(performance.now()>until)throw Error('frame queue timeout '+signature()+' / '+busy?.id+' / '+pending.size);
   await rafLab()
 }
 const images=[...document.querySelectorAll('.canvasBox>img')].filter(e=>e.offsetWidth);
 await Promise.all(images.map(im=>im.decode()));
 if(!welcome.hidden)return;
 if(!images.length)throw Error('no visible frame')
}
async function playback(){
 const clock=()=>performance.now(),start=clock(),t=pos;
 let last=start,gap=0,updates=0,ticks=0,prev=[$('first').dataset.at,$('second').dataset.at];
 keyLab(' ');
 if(!playing)throw Error('space did not start playback');
 while(clock()-start<1700){
   await rafLab();
   let now=clock();gap=Math.max(gap,now-last);last=now;ticks++;
   const boxes=[$('first'),$('second')],stamps=boxes.map(e=>e.dataset.at);
   if(boxes.every((el,i)=>stamps[i]&&stamps[i]!==prev[i]&&el.firstChild?.complete)){
     updates++;prev=stamps;
     if(window.composed)sendHost('plane '+signature()+' '+layers())
   }
 }
 keyLab(' ');
 if(playing||pos<=t)throw Error('invalid playback state');
 sendHost('motion '+[ticks,updates,last-start,gap,pos-t].join(' '));
}
async function operate(op,n=0){
 switch(op){
 case 'tab':keyLab('Tab');break;
 case 'backtab':keyLab('Tab',{shiftKey:true});break;
 case 'esc':keyLab('Escape');break;
 case 'space':keyLab(' ');break;
 case 'motion':await playback();break;
 case 'seek':go(originMs/1000+n);break;
 case 'slide':{
   const x0=innerWidth/2;
   const e=x=>({button:0,clientX:x,pointerId:1});
   // The lab has no OS pointer capture. Execute the real rail handlers.
   rail.setPointerCapture=()=>{};
   rail.onpointerdown(e(x0));rail.onpointermove(e(x0-n*innerWidth/span));rail.onpointerup(e(x0));break
 }
 case 'wheel':$('shell').dispatchEvent(new WheelEvent('wheel',{deltaY:n,ctrlKey:true,cancelable:true}));break;
 case 'dbl':$('first').dispatchEvent(new MouseEvent('dblclick',{bubbles:true}));break;
 case 'next2':keyLab('ArrowRight',{shiftKey:true});break;
 case 'prev2':keyLab('ArrowLeft',{shiftKey:true});break;
 case 'fav':keyLab('f');break;
 case 'search':keyLab('k',{ctrlKey:true});break;
 case 'typed':query.value='code';query.dispatchEvent(new InputEvent('input',{bubbles:true}));await waitMs(235);break;
 case 'filter':document.querySelector('[data-scope="app/msedge"]').click();break;
 case 'code':document.querySelector('[data-scope="app/code"]').click();break;
 case 'view':document.querySelector('[data-act="@'+n+'"]').click();break;
 case 'bind':keyLab('F9',{code:'F9',ctrlKey:true,altKey:true});break;
 case 'dismissNotice':{
   const until=performance.now()+3500;
   while(!$('toast').hidden){
     if(performance.now()>until)throw Error('Shortcut feedback still visible');
     await waitMs(30)
   }
   break
 }
 case 'chord':{
    const code=({37:'ArrowLeft',107:'NumpadAdd',186:'Semicolon',123:'F12',8:'Backspace'})[n];
    keyLab(code,{code,ctrlKey:true,altKey:true});break
 }
 case 'picknext':keyLab('ArrowDown');keyLab('Enter');break;
 case 'jumptime':$('t1').value='08';$('t2').value='24';$('jumpGo').click();break;
 case 'result':document.querySelector('.hit').click();break;
 case 'selectday':keyLab('ArrowUp');keyLab('Enter');break;
 case 'repeat':for(let i=0;i<64;i++)keyLab('F9',{repeat:true,ctrlKey:true,altKey:true,code:'F9'});break;
 case 'ocrtext':$('first').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true}));break;
 case 'welcome':firstRun();break;
 case 'wgc':welcome.querySelector('[data-mode="2"]').click();break;
 case 'prefs':document.querySelector('[data-act=prefs]').click();break;
 case 'keys':document.querySelector('[data-act=keys]').click();break;
 case 'pauseTest':break;
 default:$(op).click()
 }
}
window.lab={operate,settle,signature};
if(!window.designMode){
 window.addEventListener('error',e=>sendHost('error '+e.message));
 window.addEventListener('unhandledrejection',e=>sendHost('error '+e.reason));
 window.chrome.webview.addEventListener('message',async ({data:d})=>{
   if(d.type==='frame'){d.at=originMs+d.index*2000;receive({data:d});return}
   if(d.type!=='lab')return;
   await operate(d.op,d.n);
   if(d.shot)await waitMs(370);
   await settle();sendHost('ack '+signature()+' '+layers())
 });
 (async()=>{
   await settle();
   sendHost('ack '+signature()+' '+layers())
 })()
}
