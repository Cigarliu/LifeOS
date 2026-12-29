// Build-time CSS layout -> D2D widget primitives, in 1440 x 900 DIPs.
// No screenshots, page bitmap, videos, or browser runtime in these assets.
window.primitives=(selector,skip='noscript')=>{
 const lines=[];
 const put=(...p)=>lines.push(p.map(v=>typeof v==='number'?Math.round(v*100)/100:v).join(' '));
 const c=document.createElement('canvas').getContext('2d');
 const rgba=(value,opacity=1)=>{
   if(!value||value==='none'||value==='transparent')return '00000000';
   c.clearRect(0,0,1,1);c.fillStyle=value;c.fillRect(0,0,1,1);
   const a=[...c.getImageData(0,0,1,1).data];a[3]=Math.round(a[3]*opacity);
   return a.map(x=>x.toString(16).padStart(2,'0')).join('')
 };
 function visit(el,alpha=1){
   if(el.matches(skip))return;
   const s=getComputedStyle(el),r=el.getBoundingClientRect();
   if(s.display==='none'||s.visibility==='hidden'||!r.width||!r.height)return;
   alpha*=Number(s.opacity); if(!alpha)return;
   const box=[r.x,r.y,r.width,r.height];
   if(el.matches('svg')){
     if(el.parentElement.id==='more'||el.closest('#more')){
       const d=3;
       for(let x of [-1,0,1])put('R',r.x+r.width/2+x*r.width*.3-d/2,r.y+r.height/2-d/2,d,d,d/2,rgba(s.color,alpha),0)
       return
     }
     for(const path of el.querySelectorAll('path')){
       const ps=getComputedStyle(path),m=path.getScreenCTM(),len=path.getTotalLength();
       const points=[],paths=[];let pts=[];
       for(let i=0;i<=Math.ceil(len*1.4);i++){
         const p=path.getPointAtLength(i/1.4).matrixTransform(m);
         if(pts.length&&Math.hypot(p.x-pts.at(-2),p.y-pts.at(-1))>2){paths.push(pts);pts=[]}
         pts.push(p.x,p.y)
       }
       paths.push(pts);
       for(const v of paths)if(v.length>=4)put('P',rgba(ps.fill,alpha),rgba(ps.stroke,alpha),parseFloat(ps.strokeWidth)*m.a,v.length/2,...v)
     }
     return
   }
   if(el.matches('button,input,[role=button]')){
     let k=el.id||el.dataset.act||(el.dataset.scope===''?'all':el.dataset.scope)||el.dataset.key||(el.classList.contains('hit')?'result':el.classList.contains('exitMini')?'esc':el.dataset.mode?'mode'+el.dataset.mode:'');
     if(k)put('H',...box,k)
   }
   if(el.matches('.canvasBox')){
     put('V',...box,parseFloat(s.borderTopLeftRadius)||0,Number(el.dataset.monitor),Math.floor((+el.dataset.at-originMs)/2000),+!!el.closest('.hit,#inspect'));
     return
   }
   const rad=Math.min(parseFloat(s.borderTopLeftRadius)||0,r.height/2,r.width/2);
   let col=s.backgroundColor;
   if(s.backgroundImage!=='none'&&!el.matches('#welcome')){
     const colors=s.backgroundImage.match(/rgba?\([^)]+\)/g);
     if(colors?.length)col=colors[Math.floor(colors.length/2)]
   }
   if(el.matches('.floating,.helpInner,.welcomeCard,.sheet'))put('S',...box,rad);
   if(el.matches('.hero')){put('L',...box);return}
   if(el.matches('#welcome'))col='transparent';
   const fill=rgba(col,alpha);
   if(!fill.endsWith('00'))put('R',...box,rad,fill,0);
   if(parseFloat(s.borderTopWidth)>0){
     const w=parseFloat(s.borderTopWidth);
     if(!parseFloat(s.borderRightWidth))put('R',r.x,r.y,r.width,w,0,rgba(s.borderTopColor,alpha),0)
     else put('R',Math.round(r.x)+w/2,Math.round(r.y)+w/2,Math.round(r.right)-Math.round(r.x)-w,Math.round(r.bottom)-Math.round(r.y)-w,rad,rgba(s.borderTopColor,alpha),w)
   }
   if(parseFloat(s.borderBottomWidth)&&!parseFloat(s.borderRightWidth))put('R',r.x,r.bottom-1,r.width,1,0,rgba(s.borderBottomColor,alpha),0)
   if(el.matches('.switch')){
      const x=r.x+(el.getAttribute('aria-checked')==='true'?19:3);
      put('R',x,r.y+3,18,18,9,'ffffffff',0)
   }
   const drawText=(r,t,col=s.color)=>{
    if(t)put('T',r.x,r.y,r.width,r.height,parseFloat(s.fontSize),parseInt(s.fontWeight)||400,rgba(col,alpha),el.id||'-',t.replace(/\s+/g,' '))
   };
   if(el.matches('input'))drawText(r,el.value||el.placeholder,el.value?s.color:'#68738b');
   for(const n of el.childNodes){
     if(n.nodeType===1)visit(n,alpha);
     if(n.nodeType===3&&n.nodeValue.trim()){
       const text=n.nodeValue;
       const rg=new Range();rg.selectNodeContents(n);
       const rects=rg.getClientRects();
       if(rects.length<=1)drawText(rg.getBoundingClientRect(),text.trim());
       else{
         let a=0;
         while(a<text.length){
           rg.setStart(n,a);rg.setEnd(n,a+1);
           const y=rg.getBoundingClientRect().top;let j=a+1;
           while(j<text.length){
             rg.setStart(n,j);rg.setEnd(n,j+1);
             if(Math.abs(rg.getBoundingClientRect().top-y)>2)break;
             j++
           }
           rg.setStart(n,a);rg.setEnd(n,j);
           drawText(rg.getBoundingClientRect(),text.slice(a,j).trim());a=j
         }
       }
     }
   }
 }
 document.querySelectorAll(selector).forEach(e=>visit(e));
 return lines.join('\n')+'\n'
}
