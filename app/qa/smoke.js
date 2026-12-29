(async()=>{
 const delay=ms=>new Promise(r=>setTimeout(r,ms));
 const wait=async predicate=>{
   for(let i=0;i<80;i++){if(predicate())return true;await delay(100)}
   return !!predicate();
 };
 const shot=async name=>{
   await delay(400);
   await new Promise(r=>{const f=e=>{if(e.data.type==='saved'){original.removeEventListener('message',f);r()}};original.addEventListener('message',f);original.postMessage(name)})
 };
 function check(ok,label){
    if(!ok){
      const info=[$('first').dataset.key,$('first').firstChild?.naturalWidth,$('first').offsetWidth,$('second').offsetWidth,pos,seq].join('/');
      throw Error(label+' at '+innerWidth+'x'+innerHeight+' '+info)
    }
 }
 const ready=async id=>wait(()=>(document.getElementById(id)?.querySelector('img')?.naturalWidth||0)>0);
 original.postMessage('log entry '+document.visibilityState+' '+window.innerWidth+'x'+window.innerHeight);
 const painted=await ready('first');
 original.postMessage('log stage '+document.visibilityState+' / '+painted+' / '+$('first').dataset.key+' / '+$('first').firstChild?.naturalWidth+' / seq '+seq);
 await shot('single');
 check(innerWidth===1440&&innerHeight===900&&painted,'image missing');
 check(Math.abs($('first').offsetWidth-1198)<6&&$('second').offsetWidth===0,'single geometry');
 setScreen(2);check(await ready('second'),'second image');
 check(Math.abs($('second').offsetWidth-687)<6&&$('rail').classList.contains('dualRail'),'dual geometry');
 await shot('dual');
 $('in').click();check(zoom===0,'zoom');
 const old=pos;$('previous').click();check(await wait(()=>pos<old&&pos===target),'previous');
 $('star').click();check(await wait(()=>$('star').classList.contains('on')),'bookmark');
 startSearch();check(await wait(()=>document.querySelectorAll('.hit .canvasBox img').length===6),'search');
 await shot('search');
 const apps=document.querySelectorAll('#appStrip button');
 check(apps.length===6&&$('appSelect'),'app row');
 apps[1].click();
 check(await wait(()=>document.querySelectorAll('.hit').length===5),'application filter');
 check([...document.querySelectorAll('.hit .name>span:not(.glyph)')].every(x=>x.textContent===APPS[selectedApp][0]),'application result');
 document.querySelector('.hit').click();check(!searching,'jump');
 $('more').click();document.querySelector('[data-act=prefs]').click();
 check(await wait(()=>$('login').getAttribute('aria-checked')==='false'&&!$('login').disabled),'startup default');
 check($('folder').textContent==='D:/LifeOS/History','storage folder');
 await shot('settings');
 $('login').click();check(await wait(()=>$('login').getAttribute('aria-checked')==='true'),'startup on');
 $('days').value='3';$('days').onchange();
 check(!$('applyBox').hidden&&$('apply').textContent.includes('确认'),'keep warning');
 $('help').hidden=true;
 $('more').click();document.querySelector('[data-act=diag]').click();
 check(document.querySelector('.machine')&&document.querySelector('[data-act=keepBorder]'),'diagnostics');
 check(popup.textContent.includes('副屏边框'),'two monitor readbacks');hideMenu();
 state.border={hint:true};diagnostics();
 check(document.querySelector('[data-act=requestBorder]')&&popup.textContent.includes('MSIX'),'package hint');hideMenu();
 state.border={pending:true};diagnostics();
 check(!document.querySelector('[data-act=requestBorder]'),'no duplicate requests');hideMenu();
 $('fit').click();check($('shell').classList.contains('enlarge'),'enlarge');$('fit').click();
 $('play').click();await delay(160);check(playing,'play');$('play').click();
 const cut=1798556031321;
 const row=(start,end,m)=>[start,end,m,'Code'];
 load({...state,backend:3,runs:[row(cut-3000,cut,0),row(cut+2000,cut+5000,0),row(cut-3000,cut+5000,1)],times:[[cut-3000,cut+2000],[cut-3000]],gaps:[[cut,cut+2000,1]]});
 setScreen(2);go(cut/1000);
 check(await ready('second')&&$('first').querySelector('.gap')?.textContent.includes('回溯'),'only missing lane has gap');
 await shot('gap');
 $('first').querySelectorAll('.gap button')[0].click();
 check(instant(pos)===cut-1&&await ready('first'),'one ms before cut');
 go(cut/1000);$('first').querySelectorAll('.gap button')[1].click();
 check(instant(pos)===cut+2000&&await ready('first'),'exact resume time');
 preferences();check($('backend').value==='3'&&$('borderRow').hidden,'DDA preference');
 $('help').hidden=true;
 state.border={};state.paused=false;diagnostics();document.querySelector('[data-act=lab]').click();
 check(popup.textContent.includes('系统黄边')&&document.querySelector('[data-act=labRun]'),'visible consent for benchmark');
 await shot('compare');hideMenu();
 state.paused=true;action('lab');check(!document.querySelector('[data-act=labRun]'),'no test on pause');hideMenu();
 initial=true;load({...state,runs:[row(cut,cut+1,0)],times:[[cut],[]],gaps:[]});
 check(instant(pos)===cut&&hit(0,pos).k!=='idle'&&await ready('first'),'single millisecond recording');
 original.postMessage('done');
})().catch(e=>original.postMessage('QA: '+e.message));
