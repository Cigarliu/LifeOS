#pragma once
extern "C" {
    bool rich_read(const wchar_t*,size_t,const int*,size_t,void*,
        bool(*)(void*,int,const wchar_t*,size_t,const wchar_t*,size_t,unsigned,unsigned,const int*,size_t));
    void view_drop(void*);
    void* view_parse(const char*);
    const void* view_child(const void*,const char*,size_t);
    size_t view_len(const void*);
    int64_t view_num(const void*,int64_t);
    const char* view_str(const void*,size_t*);
    char* view_dump(const void*);
    void view_free(char*);
    void view_items(const void*,void*,bool(*)(void*,const char*,size_t,const void*));
}
using OwnedMessage=std::unique_ptr<void,decltype(&view_drop)>;
struct Json {
    const void* ptr=nullptr;
    Json operator[](const string& key)const{return {view_child(ptr,key.c_str(),0)};}
    Json operator[](size_t i)const{return {view_child(ptr,nullptr,i)};}
    int64_t num(int64_t d=0)const{return view_num(ptr,d);}
    bool boolean(bool d=false)const{return num(d)!=0;}
    string str()const{size_t n;auto s=view_str(ptr,&n);return string(s,n);}
    string dump()const{std::unique_ptr<char,decltype(&view_free)> p(view_dump(ptr),view_free);return p.get();}
    size_t size()const{return view_len(ptr);}
    vector<Json> list()const{
        vector<Json> a;auto n=size();a.reserve(n);
        for(size_t i=0;i<n;++i)a.push_back((*this)[i]);return a;
    }
    std::map<string,Json> items()const{
        std::map<string,Json> a;
        view_items(ptr,&a,[](void* o,const char* k,size_t n,const void* p){
            try {static_cast<std::map<string,Json>*>(o)->emplace(string(k,n),Json{p});return true;}
            catch(...){return false;}
        });
        return a;
    }
};
static string quote(const string& v){
    string s="\"";constexpr char digits[]="0123456789abcdef";
    for(unsigned char c:v){
        if(c<32){s+="\\u00";s+=digits[c>>4];s+=digits[c&15];}
        else {if(c=='"'||c=='\\')s+='\\';s+=c;}
    }
    return s+'"';
}
