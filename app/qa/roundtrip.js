// Drive production JS -> WebMessage -> Rust -> encrypted SQLite -> MF -> WebMessage -> image.
// Only linked into the isolated Windows integration test. No live capture requests.
(async()=>{
 const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
 async function expect(label,f){
    for(let i=0;i<80;i++){if(f())return;await sleep(55)}
    throw Error(label+' / '+($('first').dataset.empty||'')+' / '+($('toast').textContent||''))
 }
 const ready=(id,t)=>+$(id).dataset.at===t&&$(id).querySelector('img')?.naturalWidth===128;
 const luma=(id,x)=>{
   const canvas=document.createElement('canvas');canvas.width=128;canvas.height=96;
   const ctx=canvas.getContext('2d');ctx.drawImage($(id).firstChild,0,0);
   return ctx.getImageData(x,6,1,1).data[0]
 };
 await expect('initial timeline',()=>state.runs?.length===2);
 await expect('native readiness',()=>entryInfo);
 if(state.backend!==0)throw Error('expected prompt before choice');
 send('backend',{path:1});
 await expect('select WGC',()=>state.backend===1);
 diagnostics();
 if(!document.querySelector('[data-act=requestBorder]')||!state.diag['无边框授权'])throw Error('capture access UI');
 hideMenu();
 const [a,b]=state.times[0];
 await expect('initial decode',()=>ready('first',b));
 if(luma('first',5)<170||luma('first',50)>45)throw Error('wrong P picture');
 $('screens').click();document.querySelector('[data-act="@2"]').click();
 await expect('dual decode',()=>ready('second',a));
 if(luma('second',50)<70)throw Error('wrong monitor');
 document.dispatchEvent(new KeyboardEvent('keydown',{key:'Home'}));
 await expect('reverse seek',()=>ready('first',a));
 if(luma('first',5)>45)throw Error('stale picture');
 $('star').click();await expect('pin both',()=>bookmarks.some(x=>x.m===2));
 query.value='needle';startSearch();
 await expect('find OCR',()=>document.querySelectorAll('.hit').length===1);
 document.querySelector('#appStrip button[data-scope="app/demo1"]').click();
 await expect('wrong app filtered',()=>selectedApp==='app/demo1'&&document.querySelector('.noresult'));
 document.querySelector('#appStrip button[data-scope="app/demo0"]').click();
 await expect('matching app and OCR',()=>selectedApp==='app/demo0'&&document.querySelectorAll('.hit').length===1);
 document.querySelector('.hit').click();
 await expect('return to indexed frame',()=>!searching&&screen===0&&ready('first',b));
 $('more').click();document.querySelector('[data-act="pause"]').click();
 await expect('pause',()=>state.paused);
 preferences();
 await expect('startup response',()=>!$('login').disabled);
 const chord=(key,code,extra={})=>document.dispatchEvent(new KeyboardEvent('keydown',{key,code,bubbles:true,cancelable:true,...extra}));
 if(ignoredKeys!==64)throw Error('opening key burst count '+ignoredKeys);
 $('hot0').click();
 chord('F9','F9',{ctrlKey:true,altKey:true,shiftKey:true,repeat:true});
 if(watchKey!==0)throw Error('auto-repeat during key capture');
 for(const [code,vk,name] of [
   ['Semicolon',186,';'],['ArrowRight',39,'→'],['Numpad4',100,'Num 4'],['NumpadDivide',111,'Num /'],
   ['Tab',9,'Tab'],['F24',135,'F24'],['Backspace',8,'Backspace'],['Enter',13,'Enter']
 ]){
   if(shortcutVK({code})!==vk||keyLabel(0x300|vk)!=='Ctrl + Alt + '+name)throw Error('shortcut label '+code)
 }
 chord('F12','F12',{ctrlKey:true,altKey:true});
 if(watchKey!==0||globalKeys[0]!==0x320)throw Error('reserved key changed binding');
 chord('Escape','Escape');
 if(watchKey!==-1||!inSettings())throw Error('escape during shortcut capture');
 $('hot0').click();chord(';','Semicolon',{ctrlKey:true,altKey:true});
 await expect('register punctuation hotkey',()=>changingKey===-1&&globalKeys[0]===0x3ba&&$('hot0').textContent==='Ctrl + Alt + ;');
 $('hot0').click();chord('+','NumpadAdd',{ctrlKey:true,altKey:true});
 await expect('register numpad hotkey',()=>changingKey===-1&&globalKeys[0]===0x36b&&$('hot0').textContent==='Ctrl + Alt + Num +');
 $('hot0').click();chord('F9','F9',{ctrlKey:true,altKey:true,shiftKey:true});
 await expect('register global rewind shortcut',()=>changingKey===-1&&$('hot0').textContent==='Ctrl + Alt + Shift + F9');
 $('hot1').click();chord('F9','F9',{ctrlKey:true,altKey:true,shiftKey:true});
 await expect('reject duplicate binding',()=>changingKey===-1&&globalKeys[1]===0x350&&$('toast').textContent.includes('不能使用同一'));
 $('hot1').click();chord('g','KeyG',{ctrlKey:true,shiftKey:true});
 await expect('register global pause shortcut',()=>changingKey===-1&&globalKeys[1]===0x647);
 $('resetKey0').click();
 await expect('restore rewind',()=>changingKey===-1&&globalKeys[0]===0x320);
 $('resetKey1').click();
 await expect('restore pause',()=>changingKey===-1&&globalKeys[1]===0x350);
 $('indexing').click();
 await expect('index disabled',()=>!state.ocr);
 closeSheet();
 await expect('decoded frame before manual OCR',()=>ready('first',b));
 $('first').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true}));
 await expect('manual OCR on blank synthetic picture',()=>$('extracted')?.value==='没有识别到文字');
 closeSheet();
 preferences();
 $('indexing').click();
 await expect('index enabled',()=>state.ocr);
 $('backend').click();pick.querySelector('[data-key="3"]').click();
 await expect('persist DDA preference',()=>state.backend===3&&$('borderRow').hidden);
 $('days').click();pick.querySelector('[data-key="14"]').click();$('apply').click();
 await expect('retention update',()=>state.prefs.days===14);
 closeSheet();
 $('more').click();document.querySelector('[data-act="privacy"]').click();
 document.querySelector('[data-act="all"]').click();
 document.querySelector('[data-act="eraseall"]').click();
 await expect('delete old surfaces',()=>state.runs.length===0&&bookmarks.length===0&&!$('first').firstChild&&!$('second').firstChild);
 await sleep(200);bridge.postMessage('done')
})().catch(e=>window.chrome.webview.postMessage('Round trip '+e.message));
