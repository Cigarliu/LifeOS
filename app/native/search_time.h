#pragma once
// Restrict all inference to full, separated prefixes. Never drop an
// unrecognised token or rewrite a path, command, number or quoted literal.
static bool searchTime(wstring& term,int64_t pos,int period,bool literal,wstring& label,int64_t& a,int64_t& b){
    label.clear();
    if(term.size()>1&&term.front()==L'"'&&term.back()==L'"'){
        term=term.substr(1,term.size()-2);literal=true;
    }
    if(period==1||period==2)return parseDate(period==1?L"今天":L"昨天",pos,a,b);
    if(period==3){a=std::max<int64_t>(0,pos-900000);b=pos+900001;return true;}
    if(period==4)return parseDate(wide(dateLabel(pos)),pos,a,b);
    if(period==5){
        auto d=clockParts(int64_t(std::time(nullptr))*1000);
        d.tm_mday-=6;d.tm_hour=d.tm_min=d.tm_sec=0;d.tm_isdst=-1;
        a=int64_t(std::mktime(&d))*1000;
        int64_t ignore=0;
        return a>=0&&parseDate(L"今天",pos,ignore,b);
    }
    if(literal||term.empty())return false;
    size_t n=std::min<size_t>(24,term.size());
    for(;n>0;--n){
        if(n<term.size()&&term[n]!=L' '&&term[n]!=L'\t')continue;
        auto prefix=term.substr(0,n);
        if(prefix==L"最近 15 分钟"||prefix==L"最近15分钟"){
            b=int64_t(std::time(nullptr))*1000+1000;a=b-900000;
        }else if(prefix.ends_with(L"上午")||prefix.ends_with(L"下午")){
            auto d=prefix.substr(0,n-2);
            if(d.empty())d=L"今天";
            if(!parseDate(d,pos,a,b)||b-a<20*3600000)continue;
            auto date=clockParts(a);int hour=prefix.ends_with(L"上午")?6:12;
            a=asLocal(date.tm_year+1900,date.tm_mon+1,date.tm_mday,hour,0,0);
            b=asLocal(date.tm_year+1900,date.tm_mon+1,date.tm_mday,hour+6,0,0);
            if(a<0||b<=a)continue;
        }else if(!parseDate(prefix,pos,a,b))continue;
        label=prefix;
        auto next=term.find_first_not_of(L" \t",n);
        term=next==wstring::npos?L"":term.substr(next);
        return true;
    }
    return false;
}
