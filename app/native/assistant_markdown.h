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
        ComPtr<IDWriteTextLayout> run;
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

    static vector<Block> parse(const wstring& input,const Anchors& anchors){
        vector<Block> out;
        vector<int> pins;
        for(auto [offset,id]:anchors)if(offset<=input.size()){
            pins.push_back(int(offset));pins.push_back(id);
        }
        auto append=[](void* ctx,int kind,const wchar_t* value,size_t len,const wchar_t* label,size_t count,unsigned gap,unsigned indent,const int* spans,size_t n)->bool{
            try{
                auto& blocks=*static_cast<vector<Block>*>(ctx);
                if(kind>=0){
                    auto& b=blocks.emplace_back();
                    b.kind=Kind(kind);b.gap=float(gap);b.indent=float(indent);
                    b.key.assign(value,len);b.label.assign(label,count);
                }else{
                    auto& c=blocks.back().cells.emplace_back();
                    c.value.assign(value,len);
                    for(size_t i=0;i<n;i++,spans+=4)c.spans.push_back({Style(spans[0]),unsigned(spans[1]),unsigned(spans[2]),spans[3]});
                }
                return true;
            }catch(...){return false;}
        };
        ensure(rich_read(input.c_str(),input.size(),pins.data(),pins.size()/2,&out,append),"Markdown");
        return out;
    }
};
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
    auto blocks=AskMarkdown::parse(t.answer,t.anchors);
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
    auto blocks=M::parse(answer,pins);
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
