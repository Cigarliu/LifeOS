// Embedded in Model. The host returns hasKey, never the stored secret.
struct ProviderEdit {
    std::array<wstring,6> input{{L"",L"",L"",L"32768",L"2048",L""}};
    bool soulPage=false,soulEdited=false,soulFollow=true;
    int soulScroll=0,soulLimit=0;
    wstring originalSoul;
    void resetSoul(){
        if(!input[5].empty())note(L"目标已变更，原有灵魂设定不会发送给新模型。");
        input[5].clear();originalSoul.clear();soulEdited=false;soulScroll=0;
    }
    bool enabled=false,hasKey=false,clearKey=false,showKey=false;
    bool confirmText=true,directTextChosen=false;
    bool tools=true,vision=false,thinking=false,env=false;
    bool loaded=false,error=false,saving=false;
    int field=-1,effort=0,offset=0,index=0;
    string popup,pending;
    wstring status;
    vector<wstring> models;
    void resetConfirmation(){confirmText=true;directTextChosen=false;}
    string confirmationFields(bool save)const{
        string fields=confirmText?",\"confirmText\":true":",\"confirmText\":false";
        if(save&&directTextChosen&&!confirmText)fields+=",\"directTextChosen\":true";
        return fields;
    }
    void eraseKey(){
        auto& key=input[1];
        if(!key.empty()){
            volatile wchar_t* p=key.data();
            for(size_t i=0;i<key.size();++i)p[i]=0;
            key.clear();
        }
        showKey=false;
    }
    int limit(int index) const{
        auto& text=input[index];int value=0;
        for(auto c:text){
            if(c<L'0'||c>L'9'||value>2000000)return -1;
            value=value*10+(c-L'0');
        }
        return value;
    }
    int menuCount() const{return popup=="models"?int(models.size()):6;}
    void browse(int target){
        index=std::clamp(target,0,std::max(0,menuCount()-1));
        offset=std::clamp(offset,index-5,index);
    }
    void note(wstring message,bool failed=false){status=std::move(message);error=failed;}
} provider;
static constexpr const char* efforts[]={"auto","none","low","medium","high","xhigh"};
static constexpr const wchar_t* effortNames[]={L"自动",L"关闭",L"低",L"中",L"高",L"极高"};
int64_t providerId=0;
bool providerLoaded=false,providerReadFailed=false,visionEnabled=false,historyTools=false;
int64_t configRevision=0;
string configuredBase;
wstring configuredModel;
string configReturn="-";
bool editingProvider() const{
    return sheet=="model"&&provider.field>=0&&provider.popup.empty()&&!provider.saving&&provider.loaded;
}
bool editingText() const{return editingProvider()||editingSearch()||chatEditing();}
wstring& editBuffer(){return editingProvider()?provider.input[provider.field]:chatEditing()?chatDraft:query;}
void providerAction(const string& action);
void providerChanged();
void providerMessage(const Json& j);
void providerFocus(int field);
void loadProvider();
