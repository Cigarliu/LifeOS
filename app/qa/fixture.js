// Injected only in cargo test. No device, user data, or capture APIs.
const original=window.chrome?.webview;
window.addEventListener("error",e=>original.postMessage("Exception: "+e.message+" at "+e.lineno));
const fixture=(()=>{
 const history=[[],[]],runs=[],icons={},names=['msedge','Code','WeChat','explorer','Notepad','Photos'];
 const colors=['#1e92d6','#465df4','#11b580','#f9ac1b','#33abc7','#b162e3'];
 function surface(m){
    const c=document.createElement('canvas');c.width=1600;c.height=900;
    const g=c.getContext('2d');
    function rect(x,y,w,h,r,col){g.beginPath();g.roundRect(x,y,w,h,r);g.fillStyle=col;g.fill()}
    function txt(t,x,y,sz,col='#1c2c4b',weight=500){
      g.font=weight+' '+sz+'px "Segoe UI","Microsoft YaHei UI",sans-serif';g.fillStyle=col;g.fillText(t,x,y)
    }
    function gradient(y,h,...cols){const fill=g.createLinearGradient(0,y,0,y+h);cols.forEach((v,i)=>fill.addColorStop(i/(cols.length-1),v));return fill}
    function card(x,y,w,h,col){
      g.shadowColor='#122e5c66';g.shadowBlur=45;g.shadowOffsetY=20;rect(x,y,w,h,14,col);
      g.shadowBlur=g.shadowOffsetY=0;
    }
    rect(0,0,1600,900,0,gradient(0,900,'#83afd3','#c1e0fa','#6887e7'));
    for(let i=0;i<15;i++){g.fillStyle='hsla('+(202+i*2)+',95%,'+(60-i)+ '%,.67)';g.beginPath();g.ellipse(900+i*5,900,610-i*13,300-i*13,-.7+i*.04,0,Math.PI*2);g.fill()}
    ['此电脑','资料','回收站','Code','浏览器','微信'].forEach((t,i)=>{rect(36,28+i*95,36,36,9,colors[(i+3)%6]);txt(t,30,87+i*95,16,'white')});
    card(122,125,1100,660,'#202639');
    for(let i=0;i<21;i++)txt((i+1)+'   '+['fn render() {','  // preview','  let time =','  frame.at();','}'][i%5],140,174+i*28,15,'#a1cbea');
    card(240,62,1190,728,'#f0f5fc');
    rect(240,111,1190,41,0,'white');rect(340,117,986,29,14,'#edf1f8');
    txt(m?'协作记录   ×':'山脊之上 · 航拍影像志     ×',280,94,17);txt('−       □       ×',1286,93,18);
    txt('‹     ›    ↻',260,137,19);txt(m?'本地工作区   /   消息':'本地相册   /   stories   /   alpine',362,138,15);
    if(!m){
       rect(240,152,1190,638,0,gradient(152,638,'#cb7d74','#633f5b','#25345b','#101b34'));
       for(let j=0;j<7;j++){
         g.fillStyle=['#f7b293','#d9857b','#a75b61','#764961','#454465','#2a3450','#1d253e'][j];
         g.beginPath();g.moveTo(240,790);
         for(let x=240;x<=1430;x+=2){
           let y=332+j*59+55*Math.sin(x/231+j*.49)+42*Math.cos(x/48)+21*Math.sin(x/19+j*.34)+12*Math.cos(x/6)+6*Math.sin(x*2);
           g.lineTo(x,y)
         }g.lineTo(1430,790);g.fill()
       }
       txt('△  A E R I A',292,212,23,'white',650);txt('影像志       目的地       关于我们        ⌕',1060,208,17,'white');
       txt('F I E L D    N O T E S    /    0 7',298,557,15,'white');
       txt('山脊之上',298,647,68,'white',650);txt('Dolomites, Italy',301,693,29,'white');txt('46°31′ N    12°03′ E',301,752,15,'#c8d3e1');
       txt('0 1    ────────    0 6         〈    〉',1110,754,18,'white')
    }else{
       rect(240,152,1190,638,0,'#f8fafc');rect(240,152,314,638,0,'#e7edf7');
       ['项目讨论','前端设计','影像资料','开发记录','飞行日志','工作笔记'].forEach((v,i)=>{rect(260,195+i*83,49,49,12,colors[i]);txt(v,326,221+i*83,20);txt('今天  15:4'+i,328,245+i*83,14,'#7a899e')});
       txt('项目讨论',592,205,23);rect(590,255,52,52,14,colors[3]);rect(661,255,434,62,12,'#e6edf7');txt('双屏时间轴的交互已经对齐。',686,292,21);
       rect(965,378,385,60,12,'#9cedae');txt('再看一下拖动和回放的效果。',984,416,21);
       rect(590,510,52,52,14,colors[1]);rect(662,510,307,62,12,'#e6edf7');txt('好的，正在验证。',686,548,21);
       rect(580,644,818,112,15,'#fff');txt('输入消息',603,687,18,'#8a96ab')
    }
    rect(0,844,1600,56,0,'#e6f2ff');txt('☀   22°C',28,879,18);txt('15:42',1510,879,17);
    colors.forEach((v,i)=>rect(649+i*55,855,33,33,8,v));
    return c.toDataURL('image/jpeg',.95).split(',')[1];
 }
 const images=window.sampleFrames||[surface(0),surface(1)];
 const center=new Date(2026,11,28,15,42,15).getTime();
 for(let m=0;m<2;m++){
   let a=center-2400000;
   for(let i=0;i<25;i++){
     let b=a+(i%3===0?192000:162000);
     let k=names[(i+(m?1:5))%6];if(a<=center&&b>center)k=m?'WeChat':'msedge';
     runs.push([a,b,m,k]);history[m].push(a);a=b
   }
 }
 let cb;
 function respond(data){setTimeout(()=>cb({data}),3)}
 return {addEventListener:(_,f)=>cb=f,postMessage(s){
   if(['startDDA','startWGC','close'].includes(s)){window.confirmed=s;return}
   let {cmd,id,m,t,add,app,enable}=JSON.parse(s);
   if(cmd==='startup')respond({type:'startup',code:enable?1:0});
   if(cmd==='ready'){respond({type:'timeline',icons,runs,times:history,stars:[],paused:false,backend:2,prefs:{days:7,gib:2,folder:'D:/LifeOS/History'},border:{allowed:true},diag:{'历史库':'12.8 MiB · 314 帧',GPU:'QA','无边框授权':'Windows 已允许','主屏边框':'已请求无黄边 · false','副屏边框':'已请求无黄边 · false'},ocr:true});setTimeout(()=>go(center/1000),20)}
   if(cmd==='frame')respond({type:'frame',id,image:images[m],at:t});
   if(cmd==='star')respond({type:'stars',stars:add?[[m,t]]:[]});
   if(cmd==='text')respond({type:'text',text:'QA · 画面文字'});
   if(cmd==='find')respond({type:'hits',id,rows:runs.filter(x=>!app||x[3].toLowerCase()===app).slice(app?0:8,app?5:14).map(([a,b,m,k])=>[m,a,k])})
 }};
})();
