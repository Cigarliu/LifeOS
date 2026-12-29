// Only the input device and archive are synthetic. Buttons, geometry, keyboard,
// search, timeline and overlay state machines come from app/ui/index.html.
const originMs=+new Date(2026,11,28,15,0,0), apps=['msedge','Code','WeChat','explorer','Notepad','Photos'];
const rows=[],times=[[],[]],sendHost=s=>window.chrome.webview.postMessage(s);
let receive,labLogin=false,labData,liveReady=false;
for(let m=0;m<2;m++){
 for(let j=0;j<12;j++)rows.push([originMs+j*100000,originMs+(j+1)*100000,m,apps[(j+m*2)%6]]);
 for(let j=0;j<600;j++)times[m].push(originMs+j*2000)
}
const reply=data=>queueMicrotask(()=>receive({data}));
const bridge={addEventListener:(_,f)=>receive=f,postMessage(s){
 if(s.startsWith('keySet')){
   const [key,value]=s.slice(6).split(':').map(Number);
   let values=globalKeys.slice(),result=values[1-key]===value?2:0;
   if(!result)values[key]=value;
   queueMicrotask(()=>handleKeys({values,result,active:[true,true],ignored:0}));
   return
 }
 if(s==='close'||s.startsWith('key')||s.startsWith('start'))return;
 const {cmd,id,m,t,thumb,add,app,enable,path,q,filter}=JSON.parse(s);
 switch(cmd){
 case 'ready':
    initial=false;pos=originMs/1000+600;
    labData={type:'timeline',icons:{},runs:rows,times,stars:[],backend:3,border:{},paused:false,ocr:true,
     prefs:{days:7,gib:2,folder:'D:/LifeOS/History'},diag:{'历史库':'12.8 MiB · 314 帧','版本':'0.4.5','采集':'DDA · 双屏','编码格式':'HEVC / AVC','数据':'DPAPI · 合成素材'}};
    reply(labData);break;
 case 'startup':if(enable!==undefined)labLogin=enable;reply({type:'startup',code:+labLogin});break;
 case 'star':labData.stars=add?[[m,t]]:[];reply({type:'stars',stars:labData.stars});break;
 case 'ocr':labData.ocr=!labData.ocr;reply(labData);break;
 case 'backend':labData.backend=path;reply(labData);break;
 case 'frame':{
   const n=Math.floor((t-originMs)/2000);
   if(window.designMode)reply({type:'frame',at:originMs+n*2000,id,image:window.sampleFrames[m]});
   else sendHost('need '+[id,m,n,+thumb].join(' '));
   break
 }
 case 'find':{
   const matches=rows.filter(x=>(!app||x[3].toLowerCase()===app)&&(filter==='all'||String(x[2])===filter)&&(!q||x[3].toLowerCase().includes(q)));
   const hits=matches.slice(0,6).map(([a,b,i,k],j)=>[i,a+2000*(j+1),k]);
   reply({type:'hits',id,rows:hits});break
 }
 case 'text':reply({type:'text',id,text:'山脊之上 · 航拍影像志'});break
 }
}};
