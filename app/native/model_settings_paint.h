// Model editor rendered inside Surface. Authored secrets are transient and
// deliberately excluded from the long-lived DirectWrite layout map.
void configField(Rect box,int i,const wstring& placeholder){
    auto& c=model.provider;auto id="cfg/field"+std::to_string(i);
    const bool active=model.editingProvider()&&c.field==i;
    round(box,11,0xffffffed);
    round(box,11,active?0x7597ffff:hover==id?0xb2c5efff:0x415f971e,active?1.4f:1.f);
    auto field=box;field.left+=12;field.right-=12;
    if(i==1||i==2)field.right-=30;
    if(c.loaded&&!c.saving)hit(box,id,false);
    auto& source=c.input[i];auto k=std::min(source.size(),model.caret);
    auto value=i==1&&!c.showKey?wstring(source.size(),L'•'):source;
    if(active)value.insert(k,i==1?wstring(model.composition.size(),L'•'):model.composition);
    auto size=field.right-field.left;
    if(value.empty()){
        text(field,placeholder,13.5f,400,0x7484a4ff);
        if(active)round(rect(field.left,field.top+11,1.4f,19),1,indigo);
    }else{
        ComPtr<IDWriteTextLayout> entry;
        auto format=layout(L" ",14,400,25,40);
        OK(write->CreateTextLayout(value.data(),UINT32(value.size()),format.Get(),131072,41,&entry));
        DWRITE_TEXT_METRICS metrics{};entry->GetMetrics(&metrics);
        FLOAT advance=0,dy=0;DWRITE_HIT_TEST_METRICS caret{};
        if(active)entry->HitTestTextPosition(UINT32(k+model.composition.size()),FALSE,&advance,&dy,&caret);
        auto origin=field.left-std::max(0.f,advance-size+4);
        dc->PushAxisAlignedClip(field,D2D1_ANTIALIAS_MODE_ALIASED);
        if(active&&model.selecting)round(rect(origin,field.top+9,metrics.widthIncludingTrailingWhitespace,23),3,0x2176f72b);
        dc->DrawTextLayout({origin,field.top},entry.Get(),brush(ink));
        if(active)round(rect(origin+advance,field.top+11,1.4f,19),1,indigo);
        dc->PopAxisAlignedClip();
        if(i==1)std::fill(value.begin(),value.end(),0);
    }
    if(i==1){
        float x=box.right-22,y=box.top+20.5f;
        auto enabled=!source.empty()&&!c.saving;
        auto penColor=enabled?indigo:0x8d9ab3ff;
        dc->DrawEllipse({{x,y},8,5.5f},brush(penColor),1.2f);
        round(rect(x-2.5f,y-2.5f,5,5),2.5f,penColor,1.25f);
        if(!c.showKey)dc->DrawLine({x-7,y-7},{x+7,y+7},brush(penColor),1.4f);
        if(enabled)hit(rect(x-16,y-16,32,32),"cfg/eye",false);
    }
    if(i==2){
        auto menu=rect(box.right-38,box.top,36,41);
        if(hover=="cfg/models")round(rect(menu.left+3,menu.top+6,29,29),9,0x4067df12);
        chevron(menu.left+18,menu.top+21,c.popup=="models");
        if(c.loaded&&!c.saving)hit(menu,"cfg/models",false);
    }
}
// The personal preference buffer is private. Build its transient layout
// directly instead of using the persistent UI-label cache.
struct SoulLayout{
    ComPtr<IDWriteTextLayout> layout;
    float x=0,y=0,height=0;
    static constexpr float px=439,py=258,width=562,visible=368;
};
SoulLayout soulEdit(){
    auto& c=model.provider;
    auto value=c.input[5];auto at=std::min(value.size(),model.caret);
    if(c.field==5){value.insert(at,model.composition);at+=model.composition.size();}
    SoulLayout edit;
    auto format=layout(L" ",14.5f,400,25,40);
    OK(write->CreateTextLayout(value.c_str(),UINT32(value.size()),format.Get(),edit.width,60000,&edit.layout));
    auto l=edit.layout.Get();
    l->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    l->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    l->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,24,18);
    DWRITE_TEXT_METRICS metrics{};l->GetMetrics(&metrics);
    DWRITE_HIT_TEST_METRICS hit{};
    l->HitTestTextPosition(UINT32(at),FALSE,&edit.x,&edit.y,&hit);
    edit.height=std::max(metrics.height,edit.y+24);
    return edit;
}
void placeSoulCaret(float x,float y){
    auto edit=soulEdit();
    BOOL tail=FALSE,inside=FALSE;
    DWRITE_HIT_TEST_METRICS m{};
    if(SUCCEEDED(edit.layout->HitTestPoint(x,y,&tail,&inside,&m))){
        model.caret=std::min<size_t>(model.provider.input[5].size(),m.textPosition+(tail?m.length:0));
        model.selecting=false;model.provider.soulFollow=true;
    }
}
void soulEditor(){
    auto& c=model.provider;
    auto editor=soulEdit();
    c.soulLimit=std::max(0,int(std::ceil(editor.height-editor.visible)));
    if(c.soulFollow&&c.field==5){
        if(editor.y<c.soulScroll)c.soulScroll=int(editor.y);
        if(editor.y+24>c.soulScroll+editor.visible)c.soulScroll=int(editor.y+24-editor.visible);
        c.soulFollow=false;
    }
    c.soulScroll=std::clamp(c.soulScroll,0,c.soulLimit);
    sparkle(436,88,24);
    text(rect(460,65,255,43),L"灵魂设定",20,620,ink);
    closeButton(rect(984,70,33,33),"cfg/soulBack");
    round(rect(423,119,594,1),0,0x3e58871a);
    text(rect(423,139,587,28),L"你希望 Ask LifeOS 怎样和你合作？",16,600,ink);
    text(rect(423,174,590,26),L"可以写下习惯的称呼、回答风格和工作偏好。留空使用默认行为。",13.5f,400,muted);
    text(rect(423,210,305,24),L"自定义提示词",13.5f,550,ink);
    text(rect(783,210,234,24),std::to_wstring(c.input[5].size())+L" / 2000",12,450,muted,2);
    auto box=rect(423,242,594,400);
    round(box,14,0xffffffff);round(box,14,c.field==5?0x91adffff:0xd1def7ff,1.15f);
    hit(box,"cfg/field5",false);
    auto area=rect(editor.px,editor.py,editor.width+2,editor.visible);
    dc->PushAxisAlignedClip(area,D2D1_ANTIALIAS_MODE_ALIASED);
    auto y=editor.py-c.soulScroll;
    if(c.input[5].empty()&&model.composition.empty()){
        auto hint=layout(L"例如，直接给我结论，技术细节按需展开。\n\n回顾工作时，优先引用能点开的时间。证据不足就告诉我还缺什么。\n如果我的判断有问题，请直接指出来。",14.5f,400,editor.width,200,true);
        hint->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,24,18);
        dc->DrawTextLayout({editor.px,y},hint.Get(),brush(0x8292afff));
    }
    if(model.selecting&&c.field==5){
        DWRITE_HIT_TEST_METRICS rects[32]{};UINT32 count=0;
        editor.layout->HitTestTextRange(0,UINT32(c.input[5].size()),editor.px,y,rects,32,&count);
        if(count>32)round(area,2,0x2176f721);
        else for(UINT32 n=0;n<count;++n){
            auto r=rects[n];round(rect(r.left,r.top,r.width,r.height),2,0x2176f726);
        }
    }
    dc->DrawTextLayout({editor.px,y},editor.layout.Get(),brush(ink));
    if(c.field==5)round(rect(editor.px+editor.x,y+editor.y+2,1.3f,20),.5f,indigo);
    dc->PopAxisAlignedClip();
    if(c.soulLimit){
        auto h=std::max(18.f,editor.visible*editor.visible/editor.height);
        round(rect(1009,editor.py+(editor.visible-h)*c.soulScroll/c.soulLimit,3,h),1.5f,0x5470a54d);
    }
    text(rect(423,660,592,25),L"提问时会把这段文字发给当前模型。请勿填写密钥或其他敏感信息。",13,450,muted);
    text(rect(423,687,592,25),L"工具权限、检索范围和截图确认仍由 LifeOS 控制。",13,450,muted);
    round(rect(423,752,594,1),0,0x4961921e);
    auto reset=rect(415,776,110,41);
    text(reset,L"恢复默认",13,450,hover=="cfg/soulReset"?indigo:muted,1);hit(reset,"cfg/soulReset",false);
    button(rect(779,776,105,41),"cfg/soulBack",L"取消");
    button(rect(895,776,122,41),"cfg/soulDone",L"完成",true);
}
void memoryEditor(){
    auto& c=model.provider;
    sparkle(436,88,24);text(rect(460,65,340,43),L"记忆与上下文",20,620,ink);
    closeButton(rect(984,70,33,33),"cfg/memoBack");
    round(rect(423,119,594,1),0,0x3e58871a);
    auto pref=[&](float y,const string& id,const wchar_t* title,const wchar_t* desc,bool on,bool enabled){
        text(rect(423,y,510,30),title,15,570,enabled?ink:muted);
        text(rect(423,y+31,566,26),desc,13,420,muted);
        round(rect(975,y+3,42,25),13,on?0x2477f7ff:0xaab9cfff);
        round(rect(975+(on?20.f:3.f),y+6,19,19),10,0xffffffff);
        if(enabled)hit(rect(423,y,594,56),id,false);
    };
    pref(142,"cfg/memoToggle",L"允许此模型按需读取个人偏好",
        c.tools?L"模型可查阅下方偏好。新增建议需你确认，默认不共享。":L"需先启用工具调用。",c.memories,c.tools);
    pref(213,"cfg/memoSummary",L"长对话自动摘要",L"允许向同一模型额外发送较早问答生成摘要，可能计费。关闭时仅本地精简。",c.summarize,true);
    round(rect(423,288,594,1),0,0x3e58871a);
    text(rect(423,306,350,30),L"个人偏好  ·  "+std::to_wstring(c.notes.size()),15,580,ink);
    if(!c.notes.empty()){
        auto clear=rect(900,306,117,30);
        text(clear,c.memoConfirm==-1?L"确认全部清空":L"清空偏好",13,450,c.memoConfirm==-1?0xbc404bff:muted,2);
        hit(clear,"cfg/memoClear",false);
    }
    configField(rect(423,352,475,41),6,L"添加称呼、术语或工作习惯");
    button(rect(910,352,107,41),"cfg/memoSave",c.memoEdit?L"更新":L"添加",true);
    if(c.notes.empty())text(rect(423,430,594,98),c.memoryBusy?L"正在读取…":L"还没有保存偏好",14,450,muted,1);
    for(size_t n=c.memoPage*5;n<c.notes.size()&&n<c.memoPage*5+5;++n){
        float y=408.f+48.f*(n%5);
        auto& [key,body]=c.notes[n];
        auto edit="cfg/memoItem"+std::to_string(n),drop="cfg/memoDrop"+std::to_string(n);
        auto row=rect(423,y,510,44);
        if(hover==edit||c.memoEdit==key)round(row,10,0xdde9ff9a);
        text(rect(433,y,482,44),fitLabel(body,482,14,450),14,450,ink);
        hit(row,edit,false);auto del=rect(935,y,82,44);
        text(del,c.memoConfirm==key?L"确认删除":L"移除",13,450,c.memoConfirm==key?0xbc404bff:muted,2);hit(del,drop,false);
        round(rect(433,y+46,584,1),0,0x3e588712);
    }
    if(c.memoEdit)button(rect(423,659,107,34),"cfg/memoReset",L"取消编辑");
    if(c.memoPage)button(rect(825,659,90,34),"cfg/memoPrev",L"上一页");
    if((c.memoPage+1)*5<c.notes.size())button(rect(927,659,90,34),"cfg/memoNext",L"下一页");
    text(rect(423,704,594,25),L"对话和偏好由 Windows 加密保存。偏好增删立即生效，清空对话时保留。",13,430,muted);
    text(rect(423,732,594,25),L"访问权限和摘要设置随模型保存。请勿填写密钥等敏感信息。",13,430,muted);
    text(rect(423,776,456,41),c.status,13,450,c.error?0xbc404bff:muted);
    button(rect(900,776,117,41),"cfg/memoBack",L"返回",true);
}

void modelEditor(){
    auto& c=model.provider;
    auto box=rect(392,44,656,812);
    round(viewport(),0,0x26365627);askBackdrop(box);
    if(c.memoryPage){memoryEditor();return;}
    if(c.soulPage){soulEditor();return;}
    auto soul=rect(837,69,128,36);
    if(c.loaded&&!c.saving&&c.pending.empty()){
        round(soul,12,hover=="cfg/soul"?0xe1eaffff:0xeef3ffff);
        text(soul,c.input[5].empty()?L"灵魂设定   ›":L"灵魂设定  ·  已设",13,500,indigo,1);
        hit(soul,"cfg/soul",false);
    }
    sparkle(436,88,24);
    text(rect(460,65,160,43),L"编辑模型",20,620,ink);
    text(rect(614,68,240,38),L"自定义  ·  OpenAI 兼容",13,450,muted);
    closeButton(rect(984,70,33,33));
    round(rect(423,119,594,1),0,0x3e58871a);
    auto toggle=[&](float x,const string& id,const wchar_t* label,bool on){
        auto row=rect(x,129,285,34);
        auto track=rect(row.right-42,134,42,25);
        text(rect(x,129,229,34),label,14,560,ink);
        round(track,13,on?(hover==id?0x1269ebff:0x2477f7ff):(hover==id?0x94a8c6ff:0xaab9cfff));
        round(rect(track.left+(on?20:3),track.top+3,19,19),10,0xffffffff);
        if(c.loaded&&!c.saving)hit(row,id,false);
    };
    toggle(423,"cfg/enabled",L"启用 Ask LifeOS",c.enabled);
    toggle(732,"cfg/confirmText",L"发送文字前确认",c.confirmText);
    auto policy=c.confirmText?L"发送文字前可核对模型和内容。手动添加的截图每次都需确认。":
        c.tools?L"问题、最近问答和按需检索的文字将直接发给此模型。手动附图仍需确认。":
                L"问题与最近问答将直接发给此模型。手动附图仍需确认。";
    text(rect(423,164,594,22),policy,12.5f,400,muted);
    auto caption=[&](float y,const wstring& textValue){text(rect(423,y,410,24),textValue,13.5f,520,ink);};
    caption(195,L"接口地址");
    configField(rect(423,224,594,41),0,L"https://api.example.com/v1");
    caption(278,L"API Key");
    if(c.hasKey||!c.input[1].empty()){
        auto clear=rect(724,277,169,25);
        text(clear,c.hasKey&&c.input[1].empty()?L"移除密钥":L"清空密钥",12,450,hover=="cfg/remove"?indigo:muted,2);
        hit(clear,"cfg/remove",false);
    }
    configField(rect(423,307,470,41),1,c.hasKey?L"••••••••••••   已保存，输入以替换":L"粘贴密钥，无需认证时可留空");
    button(rect(903,307,114,41),"cfg/test",c.pending=="test"?L"测试中…":L"测试连接");
    caption(361,L"模型名称");
    configField(rect(423,390,470,41),2,L"输入模型 ID 或从列表中选择");
    button(rect(903,390,114,41),"cfg/list",c.pending=="list"?L"获取中…":L"获取模型");
    auto message=layout(c.status,12.5f,450,586,39,true);
    message->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,18,14);
    dc->DrawTextLayout({424,436},message.Get(),brush(c.error?0xb14134ff:0x4866a4ff),D2D1_DRAW_TEXT_OPTIONS_CLIP);
    round(rect(423,478,594,1),0,0x3d598b1d);
    if(c.loaded&&!c.saving)button(rect(859,487,158,34),"cfg/memory",L"记忆与上下文   ›");
    text(rect(423,490,250,32),L"高级配置",15,600,ink);
    auto check=[&](float x,const string& name,const wchar_t* label,bool checked){
        if(hover=="cfg/"+name)round(rect(x-7,526,108,33),9,0x4168df10);
        auto r=rect(x,534,17,17);
        round(r,5,checked?0x3774faff:0xffffffff);
        if(checked){
            dc->DrawLine({x+4,542},{x+7,545},brush(0xffffffff),1.65f);
            dc->DrawLine({x+7,545},{x+13,539},brush(0xffffffff),1.65f);
        }else round(r,5,0x8295b57f,1.1f);
        text(rect(x+25,526,81,33),label,13.5f,450,ink);
        hit(rect(x-4,526,108,33),"cfg/"+name,false);
    };
    check(423,"tools",L"工具调用",c.tools);
    check(558,"vision",L"图片输入",c.vision);
    check(696,"thinking",L"思考模式",c.thinking);
    auto effort=rect(834,524,183,37);
    round(effort,11,0xffffffdc);
    round(effort,11,0x49619226,1);
    text(rect(839,524,148,37),L"思考强度    "+wstring(model.effortNames[c.effort]),13,450,c.thinking?ink:muted,1);
    chevron(effort.right-17,effort.top+19,c.popup=="effort");
    hit(effort,"cfg/effort");
    for(int col=0;col<2;++col){
        float x=423+309.f*col;
        text(rect(x,580,280,24),col?L"最大输出长度":L"上下文长度",13.5f,520,ink);
        text(rect(x+157,580,126,24),L"Tokens",12,400,muted,2);
        configField(rect(x,612,285,41),col+3,L"输入 token 数量");
        for(int n=0;n<4;++n){
            int k=(col?8:32)<<n;
            auto choice=rect(x+73.f*n,662,65,30);
            auto id="cfg/size"+std::to_string(4*col+n);
            bool active=c.limit(3+col)==k*1024;
            round(choice,9,active?0xe2ebffff:0xffffffb9);
            round(choice,9,active?0xb3c8ffff:0x53688a16,1);
            text(choice,std::to_wstring(k)+L"K",12.5f,500,active?indigo:0x475978ff,1);hit(choice,id);
        }
    }
    if(c.tools&&c.vision){
        auto select=[&](float x,const wchar_t* label,const string& id,const wchar_t* value,bool enabled){
            auto field=rect(x+99,707,186,36);
            text(rect(x,707,98,36),label,13.5f,520,enabled?ink:muted);
            const bool active=c.popup==id.substr(4);
            round(field,11,enabled?0xffffffdc:0xffffff65);
            round(field,11,active?0x7597ffff:hover==id&&enabled?0xaac3f7ff:0x49619226,1);
            text(rect(field.left+13,707,143,36),value,13,450,enabled?ink:muted);
            chevron(field.right-17,725,active,enabled?0x627799ff:0x96a4bdff);
            if(enabled)hit(field,id,false);
        };
        select(423,L"查看历史画面","cfg/visual",model.visualNames[c.visual],true);
        select(732,L"清晰度","cfg/quality",model.qualityNames[c.quality],c.visual!=0);
    }else{
        auto note=c.vision?L"可在对话中手动附图。启用「工具调用」后可设置历史画面权限。":
                          L"启用「图片输入」和「工具调用」后，可允许模型按需查看历史画面。";
        text(rect(424,708,592,25),note,12.5f,400,muted);
    }
    round(rect(423,752,594,1),0,0x4961921e);
    auto foot=!c.tools?L"已关闭工具调用，模型无法检索历史。":
        !c.vision?L"密钥仅在此电脑上加密保存。":
        c.visual==2&&c.plainHttp()?L"范围内的画面可直接发送，HTTP 传输未加密。":
        c.visual==2?L"每轮可直接发送所选时段和屏幕内最多 6 张图。":
        c.visual==1?L"每轮提问先征得同意，再按需发送历史画面。":
                    L"模型只能查看你手动附加的图片。";
    text(rect(423,778,344,36),foot,12.5f,450,c.vision&&c.tools&&c.visual==2?0x8a531cff:muted);
    button(rect(784,776,105,41),"cfg/cancel",L"取消");
    button(rect(900,776,117,41),!c.loaded?"cfg/retry":"cfg/save",!c.loaded?L"重新读取":c.saving?L"保存中…":L"保存",true);
    if(c.saving){hits.clear();return;}
    if(c.popup.empty())return;
    hits.clear();hit(viewport(),"cfg/dismiss",false);
    if(c.popup=="visual"||c.popup=="quality"){
        static constexpr const wchar_t* accessHints[]={
            L"只允许你手动选择并确认的截图",
            L"同一轮提问只请求一次历史画面权限",
            L"所选时间和屏幕内的画面可直接发送"};
        static constexpr const wchar_t* qualityHints[]={
            L"由模型按需选择画面精度",
            L"快速浏览，减少传输量",
            L"看清画面主体，兼顾传输量",
            L"尽量保留细节，长边上限 2160 px"};
        const bool access=c.popup=="visual";
        const int n=c.menuCount(),selected=access?c.visual:c.quality;
        const auto height=12.f+60*n;
        auto drop=rect(access?423.f:732.f,700-height,285,height);
        shadow(drop,14);round(drop,14,0xfcfdffff);round(drop,14,0xffffffff,1);
        for(int i=0;i<n;++i){
            auto row=rect(drop.left+6,drop.top+6+60*i,273,59);
            auto id="cfg/choice"+std::to_string(i);
            if(c.index==i)round(row,10,0x3c72ff17);
            else if(hover==id)round(row,10,0x3c72ff0d);
            text(rect(row.left+11,row.top+5,220,24),access?model.visualNames[i]:model.qualityNames[i],
                 13.5f,550,selected==i?indigo:ink);
            text(rect(row.left+11,row.top+29,231,22),access?accessHints[i]:qualityHints[i],12,400,muted);
            if(selected==i)askIcon(row.right-18,row.top+29,"check",indigo);
            hit(row,id,false);
        }
        return;
    }
    bool list=c.popup=="models";
    const int rows=std::min(6,c.menuCount());
    Rect drop=list?rect(423,438,470,rows*35+12):rect(834,567,183,222);
    shadow(drop,14);round(drop,14,0xfcfdffff);round(drop,14,0xffffffff,1);
    for(int i=0;i<rows;++i){
        auto j=i+c.offset;auto id="cfg/choice"+std::to_string(j);
        auto row=rect(drop.left+6,drop.top+6+35*i,drop.right-drop.left-12,34);
        if(c.index==j||hover==id)round(row,9,0x3c72ff17);
        auto label=list?c.models[j]:wstring(model.effortNames[j])+L"   "+wide(model.efforts[j]);
        text(rect(row.left+10,row.top,row.right-row.left-38,34),fitLabel(label,row.right-row.left-40,13,450),13,450,ink);
        if(list?c.input[2]==label:c.effort==j)askIcon(row.right-16,row.top+17,"check",indigo);
        hit(row,id,false);
    }
    if(c.menuCount()>rows){
        auto h=std::max(9.f,210.f*6/c.menuCount());
        round(rect(drop.right-5,drop.top+6+(210-h)*c.offset/(c.menuCount()-6),3,h),1.5f,0x53638466);
    }
}
