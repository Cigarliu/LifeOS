// Included by Surface. The text parser has no Windows dependencies, JS, HTML
// processing or URL dispatch. Only host-verified UTF-16 offsets create links.
struct AskMarkdown {
    using Anchors=vector<std::pair<size_t,int>>;
    enum Kind { Body,Heading,Bullet,Quote,Code,Head,Row,Rule };
    enum Style { Strong,Emphasis,Strike,Mono,Source };
    struct Span { Style style; unsigned start,len; int ref=-1; };
    struct Cell {
        wstring value;
        vector<Span> spans;
        float x=0,w=0;
#ifndef LIFEOS_MARKDOWN_TEST
        ComPtr<IDWriteTextLayout> run;
#endif
    };
    struct Block {
        Kind kind=Body;
        wstring key,label;
        vector<Cell> cells;
        float y=0,h=0,gap=0,indent=0;
    };
    wstring source;
    Anchors anchors;
    float width=0,height=0;
    vector<Block> blocks;

    // These non-characters are reserved only in the private parsing copy.
    static constexpr wchar_t firstRef=0xfdd0;
    static bool marker(wchar_t c){return c>=firstRef&&c<firstRef+8;}
    static wstring anchored(wstring input,Anchors anchors){
        // Transport order is not part of the ID. Preserve grouped inline
        // citations at a shared offset, even if separate offsets arrive late.
        std::stable_sort(anchors.begin(),anchors.end(),[](const auto& a,const auto& b){return a.first<b.first;});
        for(auto& c:input)if(marker(c))c=0xfffd;
        size_t last=input.size();
        for(auto it=anchors.rbegin();it!=anchors.rend();++it){
            if(it->first>last||it->second<0||it->second>=8)continue;
            last=it->first;
            if(last&&last<input.size()&&input[last-1]>=0xd800&&input[last-1]<0xdc00)continue;
            input.insert(last,1,wchar_t(firstRef+it->second));
        }
        return input;
    }
    static wstring trim(const wstring& s){
        auto a=s.find_first_not_of(L" \t\r");
        return a==wstring::npos?L"":s.substr(a,s.find_last_not_of(L" \t\r")-a+1);
    }
    static bool space(wchar_t c){return c==L' '||c==L'\t';}
    static void rich(Cell& cell,const wstring& s,unsigned depth=0){
        auto& out=cell.value;
        const auto lastClose=s.rfind(L')');
        for(size_t i=0;i<s.size();){
            auto c=s[i];
            unsigned at=unsigned(out.size());
            if(marker(c)){
                cell.spans.push_back({Source,at,1,int(c-firstRef)});
                out+=wchar_t(0xfffc);++i;continue;
            }
            if(c==L'\\'&&i+1<s.size()&&wstring(L"*`_|[]~").find(s[i+1])!=wstring::npos){
                out+=s[i+1];i+=2;continue;
            }
            if(depth<3&&(c==L'`'||c==L'*'||(c==L'~'&&i+1<s.size()&&s[i+1]==L'~')||(c==L'_'&&(i==0||space(s[i-1]))))){
                size_t n=1;
                while(n<3&&i+n<s.size()&&s[i+n]==c)++n;
                auto end=s.find(wstring(n,c),i+n);
                // Suppress a partial delimiter during streaming. Do not eat
                // literal arithmetic or an identifier such as self.avoided_1.
                if((c==L'`'||n>1||end!=wstring::npos)&&
                   (c==L'`'||i+n==s.size()||!space(s[i+n]))){
                    size_t stop=end==wstring::npos?s.size():end;
                    if(c==L'`'){
                        for(size_t j=i+n;j<stop;++j){
                            if(marker(s[j]))cell.spans.push_back({Source,unsigned(out.size()),1,int(s[j]-firstRef)});
                            out+=marker(s[j])?wchar_t(0xfffc):s[j];
                        }
                    }else rich(cell,s.substr(i+n,stop-i-n),depth+1);
                    if(out.size()>at)cell.spans.push_back({c==L'`'?Mono:c==L'~'?Strike:n==1?Emphasis:Strong,at,unsigned(out.size()-at)});
                    i=end==wstring::npos?stop:end+n;continue;
                }
            }
            // Keep both label and destination as inert text.
            if(c==L'['&&depth<3&&lastClose!=wstring::npos&&i<lastClose){
                size_t sep=i+1;
                while(sep<lastClose&&s[sep]!=L']'&&s[sep]!=L'[')++sep;
                if(sep+1<lastClose&&s[sep]==L']'&&s[sep+1]==L'('){
                    auto end=s.find(L')',sep+2);
                    rich(cell,s.substr(i+1,sep-i-1),depth+1);
                    out+=L" (";rich(cell,s.substr(sep+2,end-sep-2),3);out+=L")";
                    i=end+1;continue;
                }
            }
            out+=c;++i;
        }
    }
    static vector<wstring> split(const wstring& line){
        vector<wstring> cells;
        bool code=false;
        size_t start=0;
        for(size_t i=0;i<line.size();++i){
            if(line[i]==L'\\'){++i;continue;}
            if(line[i]==L'`')code=!code;
            if(line[i]==L'|'&&!code){
                if(i)cells.push_back(trim(line.substr(start,i-start)));
                start=i+1;
            }
        }
        if(start<line.size())cells.push_back(trim(line.substr(start)));
        return cells;
    }
    static size_t columns(const wstring& divider){
        if(divider.find(L'|')==wstring::npos)return 0;
        auto parts=split(divider);
        for(const auto& c:parts){
            if(c.find_first_not_of(L":-")!=wstring::npos||c.find(L"--")==wstring::npos)return 0;
        }
        return parts.size()>1?parts.size():0;
    }
    static vector<Block> parse(const wstring& input){
        vector<wstring> lines;
        size_t a=0;
        while(a<input.size()){
            auto b=input.find(L'\n',a);
            auto line=input.substr(a,b-a);
            if(!line.empty()&&line.back()==L'\r')line.pop_back();
            lines.push_back(std::move(line));
            if(b==wstring::npos)break;
            a=b+1;
        }
        vector<Block> result;
        bool blank=false;
        auto add=[&](Kind kind,const wstring& key)->Block&{
            auto& b=result.emplace_back();b.key=key;b.kind=kind;
            b.gap=result.size()==1?0:kind==Row?0:kind==Heading?12:blank?9:kind==Bullet?5:4;
            blank=false;return b;
        };
        for(size_t i=0;i<lines.size();++i){
            auto s=trim(lines[i]);
            if(s.empty()){blank=true;continue;}
            if(s.starts_with(L"```")||s.starts_with(L"~~~")){
                auto fence=s.substr(0,3);
                auto& b=add(Code,L"");b.label=trim(s.substr(3));
                wstring refs;
                bool first=true;
                while(i+1<lines.size()){
                    const auto& line=lines[++i];
                    bool last=trim(line).starts_with(fence);
                    if(!first&&!last)b.key+=L'\n';
                    for(auto c:line){
                        if(marker(c))refs+=c;else if(!last)b.key+=c;
                    }
                    if(last)break;
                    first=false;
                }
                b.cells.emplace_back().value=b.key;
                if(!refs.empty())rich(add(Body,refs).cells.emplace_back(),refs);
                continue;
            }
            if(s.find(L'|')!=wstring::npos&&i+1<lines.size()){
                auto n=columns(trim(lines[i+1]));
                if(n&&split(s).size()==n){
                    auto row=[&](Kind kind,const wstring& key){
                        auto& b=add(kind,key);
                        auto items=split(key);
                        size_t cols=std::min<size_t>(5,n);
                        if(items.size()<cols)items.resize(cols);
                        // A narrow pane cannot show spreadsheet-width columns.
                        // Fold overflow cells into the final wrapping column.
                        for(size_t k=cols;k<items.size();++k)items[cols-1]+=L" · "+items[k];
                        for(size_t k=0;k<cols;++k)rich(b.cells.emplace_back(),items[k]);
                    };
                    row(Head,s);++i;
                    while(i+1<lines.size()&&lines[i+1].find(L'|')!=wstring::npos)
                        row(Row,trim(lines[++i]));
                    continue;
                }
            }
            if(s==L"---"||s==L"***"||s==L"___"){add(Rule,s);continue;}
            Kind kind=Body;
            wstring label;
            size_t prefix=0;
            if(s[0]==L'#'){
                auto hashes=s.find_first_not_of(L'#');
                if(hashes<=6&&space(s[hashes])){kind=Heading;prefix=hashes+1;}
            }else if(s[0]==L'>'){kind=Quote;prefix=1;}
            else if(s.size()>1&&(s[0]==L'-'||s[0]==L'+'||s[0]==L'*')&&space(s[1])){
                kind=Bullet;prefix=2;
            }else{
                auto n=s.find_first_not_of(L"0123456789");
                if(n&&n<8&&n+1<s.size()&&(s[n]==L'.'||s[n]==L')')&&space(s[n+1])){
                    kind=Bullet;label=s.substr(0,n+1);prefix=n+2;
                }
            }
            auto& b=add(kind,s);
            b.label=std::move(label);
            if(kind==Bullet)b.indent=std::min(3.f,float(lines[i].find_first_not_of(L" \t")/2))*13.f;
            rich(b.cells.emplace_back(),trim(s.substr(prefix)));
        }
        return result;
    }
};
#ifndef LIFEOS_MARKDOWN_TEST
// DirectWrite reserves an indivisible advance even when the anchor lands
// beside CJK punctuation or at a wrap boundary. Surface paints it separately.
struct AskToken final:IDWriteInlineObject {
    LONG refs=1;
    float width;
    explicit AskToken(float w):width(w){}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid,void** out) noexcept override{
        if(!out)return E_POINTER;
        *out=nullptr;
        if(iid!=__uuidof(IUnknown)&&iid!=__uuidof(IDWriteInlineObject))return E_NOINTERFACE;
        *out=static_cast<IDWriteInlineObject*>(this);AddRef();return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() noexcept override{return InterlockedIncrement(&refs);}
    ULONG STDMETHODCALLTYPE Release() noexcept override{
        auto n=InterlockedDecrement(&refs);if(!n)delete this;return n;
    }
    HRESULT STDMETHODCALLTYPE Draw(void*,IDWriteTextRenderer*,FLOAT,FLOAT,BOOL,BOOL,IUnknown*) noexcept override{return S_OK;}
    HRESULT STDMETHODCALLTYPE GetMetrics(DWRITE_INLINE_OBJECT_METRICS* m) noexcept override{
        *m={width,18,13,FALSE};return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetOverhangMetrics(DWRITE_OVERHANG_METRICS* m) noexcept override{
        *m={};return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetBreakConditions(DWRITE_BREAK_CONDITION* a,DWRITE_BREAK_CONDITION* b) noexcept override{
        *a=*b=DWRITE_BREAK_CONDITION_CAN_BREAK;return S_OK;
    }
};
// A bounded set of visible answers share the glyph cache. Stable IDs
// survive prepending an older page. Code copies parse the clicked answer
// directly, independently of the last rendered block.
AskMarkdown md;
std::map<int64_t,AskMarkdown> visibleMarkdown;
Model::AskTurn* drawingTurn=nullptr;
void clearAskMarkdown(){md=AskMarkdown{};visibleMarkdown.clear();drawingTurn=nullptr;}
wstring askCodeText(const Model::AskTurn& t,size_t index) const{
    auto blocks=AskMarkdown::parse(AskMarkdown::anchored(t.answer,t.anchors));
    if(index>=blocks.size()||blocks[index].kind!=AskMarkdown::Code)return {};
    return blocks[index].key;
}
float mdLayout(AskMarkdown::Cell& c,AskMarkdown::Kind kind){
    using M=AskMarkdown;
    bool table=kind==M::Head||kind==M::Row;
    float sz=kind==M::Heading?16.5f:kind==M::Code?13.f:table?13.5f:kind==M::Quote?14.f:14.5f;
    float line=kind==M::Heading?26.f:kind==M::Code?20.f:table?21.f:24.f;
    int weight=kind==M::Heading||kind==M::Head?600:400;
    if(c.value.empty())return line;
    // Shared layouts must never receive per-reply formatting or inline
    // objects. Reuse the format but allocate a scoped, per-cell layout.
    auto& fmt=formats[{int(sz*10),weight}];
    if(!fmt)layout(L"",sz,weight,1,1);
    OK(write->CreateTextLayout(c.value.data(),UINT32(c.value.size()),fmt.Get(),c.w,
        line*(1+c.value.size()),&c.run));
    auto p=c.run.Get();
    p->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    p->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    p->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,line,line*.5f+sz*.38f);
    if(kind==M::Code)p->SetFontFamilyName(L"Consolas",{0,UINT32(c.value.size())});
    for(const auto& span:c.spans){
        DWRITE_TEXT_RANGE r{span.start,span.len};
        switch(span.style){
        case M::Strong:p->SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD,r);break;
        case M::Strike:p->SetStrikethrough(TRUE,r);break;
        case M::Emphasis:p->SetFontStyle(DWRITE_FONT_STYLE_ITALIC,r);break;
        case M::Mono:
            p->SetFontFamilyName(L"Consolas",r);p->SetFontSize(13.5f,r);break;
        case M::Source:{
            ComPtr<IDWriteInlineObject> token;
            token.Attach(new AskToken(c.w<78?24.f:74.f));
            OK(p->SetInlineObject(token.Get(),r));break;
        }
        }
    }
    DWRITE_TEXT_METRICS metrics{};OK(p->GetMetrics(&metrics));
    return std::max(line,metrics.height);
}
float askMarkdownHeight(const wstring& answer,float width){
    using M=AskMarkdown;
    const M::Anchors empty;
    auto t=drawingTurn;
    const auto& pins=t?t->anchors:empty;
    if(md.source==answer&&md.anchors==pins&&md.width==width)return md.height;
    auto blocks=M::parse(M::anchored(answer,pins));
    float y=0;
    size_t keep=0;
    for(size_t i=0;i<blocks.size();++i){
        auto& b=blocks[i];
        y+=b.gap;
        b.y=y;
        if(b.kind==M::Bullet)b.indent+=b.label.empty()?17.f:std::max(23.f,8.f+measure(b.label,13,500));
        if(b.kind==M::Quote)b.indent=13;
        // Earlier paragraphs keep their line breaks and shaped glyphs as
        // new deltas extend the tail block. No global partial-answer cache.
        if(md.width==width&&i<md.blocks.size()){
            auto& old=md.blocks[i];
            if(old.kind==b.kind&&old.key==b.key&&old.indent==b.indent&&
               old.cells.size()==b.cells.size()){
                b.h=old.h;b.cells=std::move(old.cells);y+=b.h;
                keep+=b.cells.size();continue;
            }
        }
        if(b.kind==M::Rule)b.h=9;
        bool table=b.kind==M::Head||b.kind==M::Row;
        for(size_t j=0;j<b.cells.size();++j){
            auto& c=b.cells[j];
            float cell=width/float(b.cells.size());
            float pad=table?7.f:b.kind==M::Code?11.f:0;
            c.x=j*cell+b.indent+pad;
            c.w=std::max(1.f,cell-b.indent-2*pad);
            b.h=std::max(b.h,mdLayout(c,b.kind));
            if(++keep>128)c.run.Reset();
        }
        b.h+=table?11.f:b.kind==M::Code?41.f:0;
        y+=b.h;
    }
    md.width=width;md.height=y;md.blocks=std::move(blocks);
    md.source=answer;md.anchors=pins;
    return y;
}
void mdCell(AskMarkdown::Cell& c,AskMarkdown::Kind kind,float x,float y,float viewTop,float viewBottom){
    using M=AskMarkdown;
    if(c.value.empty())return;
    if(!c.run)mdLayout(c,kind);
    auto p=c.run.Get();
    for(const auto& span:c.spans)if(span.style==M::Mono){
        DWRITE_HIT_TEST_METRICS box[16]{};UINT32 n=0;
        // A huge inline code run is still legible in monospace. Keep visual
        // decoration bounded if the highlight exceeds the local scratch.
        if(SUCCEEDED(p->HitTestTextRange(span.start,span.len,x,y,box,16,&n))){
            for(UINT32 j=0;j<n&&j<16;++j){
                const auto& m=box[j];
                if(m.top<viewBottom&&m.top+m.height>viewTop)
                    round(rect(m.left-1,m.top+(m.height-18)*.5f,m.width+2,18),4,0x466cc012);
            }
        }
    }
    UINT fill=kind==M::Quote?0x556984ff:kind==M::Code?0x354a6fff:0x1e3050ff;
    dc->DrawTextLayout({x,y},p,brush(fill));
    auto t=drawingTurn;
    for(const auto& span:c.spans)if(span.style==M::Source&&t&&span.ref>=0&&span.ref<int(t->refs.size())){
        DWRITE_HIT_TEST_METRICS m{};FLOAT left=0,top=0;
        if(FAILED(p->HitTestTextPosition(span.start,FALSE,&left,&top,&m)))continue;
        if(y+m.top>=viewBottom||y+m.top+m.height<=viewTop)continue;
        auto id="ask/ref"+std::to_string(span.ref);
        auto& ref=t->refs[span.ref];
        bool picked=span.ref==t->pick&&ref.t==model.pos&&ref.lane==model.lane;
        auto tag=rect(x+m.left+2,y+m.top+(m.height-18)*.5f,m.width-4,18);
        round(tag,6,hover==id?0xd7e4ffff:picked?0xdfe9ffff:0xeaf0fcff);
        auto label=c.w<78?std::to_wstring(span.ref+1):wide(clockLabel(ref.t));
        text(tag,label,11.5f,500,hover==id?0x234cc5ff:0x4264a8ff,1);
        hit(tag,id,false);
    }
}
float askMarkdown(const wstring& answer,float x,float y,float width,float viewTop,float viewBottom){
    using M=AskMarkdown;
    const auto height=askMarkdownHeight(answer,width);
    // Upper bound on retained layouts even for a reply with thousands of
    // table cells. Offscreen blocks retain only their measurements.
    size_t keep=0;
    for(size_t i=0;i<md.blocks.size();++i){
        auto& b=md.blocks[i];
        auto a=y+b.y;
        bool visible=a<viewBottom&&a+b.h>viewTop;
        if(!visible){
            for(auto& c:b.cells)if(++keep>128)c.run.Reset();
            continue;
        }
        bool table=b.kind==M::Head||b.kind==M::Row;
        if(table){
            if(b.kind==M::Head)round(rect(x,a,width,b.h),5,0x526cbe0e);
            round(rect(x,a+b.h-1,width,1),0,0x5970a11c);
        }else if(b.kind==M::Rule)round(rect(x,a+4,width,1),0,0x5970a124);
        else if(b.kind==M::Bullet){
            if(b.label.empty())round(rect(x+b.indent-14,a+9.5f,5,5),2.5f,0x7f9bd7ff);
            else text(rect(x,a,b.indent-7,24),b.label,13,500,0x546b9cff,2);
        }else if(b.kind==M::Quote)round(rect(x,a+2,2,b.h-4),1,0xbbcaedff);
        else if(b.kind==M::Code){
            round(rect(x,a,width,b.h),11,0xedf2fbff);
            round(rect(x,a+29,width,1),0,0x5970a11b);
            text(rect(x+12,a,width-66,29),b.label.empty()?L"代码":b.label,12,500,0x5a7194ff);
            auto id="ask/code/"+std::to_string(i);
            auto r=rect(x+width-34,a+2,26,25);
            if(hover==id)round(r,7,0xdde7fcff);
            askIcon(x+width-21,a+14.5f,"copy",0x526e9aff);
            hit(r,id,false);
        }
        for(auto& c:b.cells)mdCell(c,b.kind,x+c.x,a+(table?5.f:b.kind==M::Code?34.f:0.f),viewTop,viewBottom);
        keep+=b.cells.size();
    }
    return height;
}
#endif
