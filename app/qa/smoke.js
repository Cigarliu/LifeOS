(async()=>{
 const delay=ms=>new Promise(r=>setTimeout(r,ms));
 const shot=async name=>{
   await delay(400);
   await new Promise(r=>{const f=e=>{if(e.data.type==='saved'){original.removeEventListener('message',f);r()}};original.addEventListener('message',f);original.postMessage(name)})
 };
 function check(ok){if(!ok){original.postMessage('failure');throw Error('UI gate')}}
 await delay(850);
 check(innerWidth===1440&&innerHeight===900&&$('first').querySelector('img')?.naturalWidth>0);
 check(Math.abs($('first').offsetWidth-1198)<6&&$('second').offsetWidth===0);
 await shot('single');
 setScreen(2);await delay(250);
 check(Math.abs($('second').offsetWidth-687)<6&&$('rail').classList.contains('dualRail')&&$('second').querySelector('img')?.naturalWidth>0);
 await shot('dual');
 $('in').click();check(zoom===0);
 const old=pos;$('previous').click();await delay(700);check(pos<old);
 $('star').click();await delay(100);check($('star').classList.contains('on'));
 startSearch();await delay(600);check(document.querySelectorAll('.hit').length===6);
 await shot('search');
 document.querySelector('.hit').click();check(!searching);
 original.postMessage('done');
})();
