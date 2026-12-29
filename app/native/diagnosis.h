// Included as Surface methods. Keep the complete clipboard export separate
// from presentation so long codec/driver strings can wrap without clipping.
void panelAction(float x,float y,float width,const string& id,const wstring& title,const wstring& hint,UINT color=0x253853ff){
    auto r=rect(x,y,width,39);
    if(id=="lab")round(r,11,0xe8f1ffff);
    hit(r,id);
    text(rect(x+12,y,width-130,39),title,13,500,color);
    text(rect(r.right-126,y,98,39),hint,12,450,0x566d91ff,2);
    float q=r.right-16;
    dc->DrawLine({q-2,y+16},{q+1,y+19},brush(0x647996cc),1.4f);
    dc->DrawLine({q+1,y+19},{q-2,y+22},brush(0x647996cc),1.4f);
}
void panelShell(Rect r,const wstring& title,const wstring& hint){
    shadow(r,20);round(r,20,0xf6f9fffb);round(r,20,0xffffffeb,1);
    text(rect(r.left+22,r.top+10,200,38),title,16,620);
    text(rect(r.right-208,r.top+10,154,38),hint,12,450,0x526783ff,2);
    auto close=rect(r.right-44,r.top+14,30,30);
    closeButton(close);
}
void diagnosticPanel(){
    constexpr float x=893,y=70,w=478,h=740;
    constexpr float px=x+14,pw=w-28;
    panelShell(rect(x,y,w,h),L"硬件诊断",L"LifeOS  0.6.3");
    float at=y+56;
    panelAction(px,at,pw,"lab",L"双屏采集对比",L"A / B / C",0x155ecbff);
    at+=40;
    if(model.report){panelAction(px,at,pw,"labOpen",L"打开上次对比报告",L"");at+=40;}
    const bool dda=model.backend==3;
    panelAction(px,at,pw,dda||!model.backend?"prefs":"access",
        dda?L"更改采集方式":!model.backend?L"选择采集方式":model.border=="allowed"?L"恢复系统黄边":L"申请无黄边采集",
        dda?L"DDA":!model.backend?L"未选择":model.border=="pending"?L"等待授权":L"WGC");
    at+=44;
    const float footer=y+h-94;
    float stop=footer;
    if(!model.probeNote.empty()){
        stop-=40;
        paragraph(rect(px+10,stop+2,pw-14,38),model.probeNote,12,false);
    }
    std::array<vector<std::pair<wstring,wstring>>,6> sections;
    auto add=[&](wstring key,wstring value){
        if(value.empty())return;
        auto has=[&](const wchar_t* v){return key.find(v)!=wstring::npos;};
        int i=key==L"异常"?0:has(L"CPU")||has(L"工作集")||has(L"本地识别")?1:
              has(L"资源复用")||has(L"屏幕")||has(L"采集")||has(L"授权")||has(L"图形")||has(L"采样")||has(L"显卡")?2:
              has(L"历史")||has(L"数据")||has(L"视频净量")||has(L"时长")?4:
              has(L"版本")||has(L"系统")||has(L"身份")?5:3;
        if(key==L"解码 / 视频处理 / 3D / 拷贝 (%)")key=L"解码 / 处理 / 3D / 拷贝";
        if(key==L"独立 / 共享显存 (MiB)")key=L"显存分配 (MiB)";
        sections[i].emplace_back(std::move(key),std::move(value));
    };
    std::wistringstream stream(model.diagnostics);
    for(wstring line;std::getline(stream,line);){
        if(line.empty())continue;
        auto cut=line.find(L"    ");
        if(cut==wstring::npos)add(L"解码路径",line);
        else add(line.substr(0,cut),line.substr(cut+4));
    }
    const wchar_t* names[]={L"需要关注",L"后台记录",L"采集与硬件",L"编码与回放",L"本地历史",L"系统"};
    auto renderRows=[&](bool paint,float dy){
        float row=at-dy;
        for(int i=0;i<6;i++){
            if(sections[i].empty())continue;
            if(paint)text(rect(px+10,row+3,200,31),names[i],12,600,i?0x536989ff:0xb3422aff);
            row+=35;
            for(auto& [key,value]:sections[i]){
                float label=std::clamp(measure(key,12)+4,120.f,167.f);
                float right=pw-label-35;
                auto p=layout(value,12.5f,450,right,4096,true);
                p->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,20,15);
                p->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                DWRITE_TEXT_METRICS m{};p->GetMetrics(&m);
                auto caption=layout(key,12,400,label,500,true);
                caption->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,20,15);
                DWRITE_TEXT_METRICS size{};caption->GetMetrics(&size);
                float height=std::max(38.f,std::ceil(std::max(size.height,m.height))+18);
                if(paint&&row<stop&&row+height>at){
                    round(rect(px+10,row,pw-20,.85f),0,0x364f821b);
                    dc->DrawTextLayout({px+10,row+9},caption.Get(),brush(0x536988ff));
                    dc->DrawTextLayout({px+pw-10-right,row+9},p.Get(),brush(i?0x243c5aff:0xb3422aff));
                }
                row+=height;
            }
            row+=6;
        }
        return row-at+dy;
    };
    float total=renderRows(false,0),available=stop-at;
    float maxY=std::max(0.f,total-available);
    model.scrollMax=int(std::ceil(maxY/20));
    model.scroll=std::clamp(model.scroll,0,model.scrollMax);
    float offset=std::min(maxY,20.f*model.scroll);
    dc->PushAxisAlignedClip({px,at,px+pw,stop},D2D1_ANTIALIAS_MODE_ALIASED);
    renderRows(true,offset);
    dc->PopAxisAlignedClip();
    if(maxY>0)round(rect(x+w-8,at+available*offset/total,3,available*available/total),1.5f,0x364f8242);
    round(rect(px+10,footer,pw-20,1),0,0x354b741f);
    panelAction(px,footer+4,pw,"measure",model.measuring?L"停止自测":L"随机定位自测",L"20 次");
    panelAction(px,footer+43,pw,"diagCopy",L"复制诊断信息",L"Ctrl + C",0x155ecbff);
}
void privacyPanel(){
    panelShell(rect(993,70,378,258),L"本机历史",L"Windows DPAPI");
    text(rect(1017,126,320,22),model.history,13,500);
    paragraph(rect(1017,156,330,63),L"保留最近 "+std::to_wstring(model.days)+L" 天，目标上限 "+std::to_wstring(model.gib)+
       L" GiB。自动清理会保留收藏所在的视频段。手动删除也会移除范围内的收藏。",12.5f,false);
    round(rect(1017,224,330,1),0,0x354b741f);
    panelAction(1005,232,354,"eraseRecent",L"删除最近 15 分钟",L"");
    panelAction(1005,272,354,"eraseAll",L"清空所有记录",L"",0xbb432fff);
}
