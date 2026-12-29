#pragma once
void Model::loadProvider(){
    send(modelCommand("modelConfig"));
}
void Model::providerFocus(int field){
    if(field<0||field>=7||(field==5)!=provider.soulPage||(field==6)!=provider.memoryPage||!provider.loaded||provider.saving)return;
    provider.field=field;provider.popup.clear();provider.showKey=false;
    caret=provider.input[field].size();selecting=false;pendingHigh=0;composition.clear();
    focus="cfg/field"+std::to_string(field);
}
void Model::providerChanged(){
    auto& c=provider;
    if(c.soulPage){c.soulFollow=true;return;}
    // Never carry a saved direct-send preference to a different provider.
    if(c.field>=0&&c.field<=2)c.resetConfirmation();
    if(c.field==0){
        // Once the destination changes, never forward an old (including
        // environment-supplied) credential, even if the user changes it back.
        bool removed=c.hasKey||!c.input[1].empty();
        c.eraseKey();c.hasKey=false;c.clearKey=true;c.models.clear();
        if(removed)c.note(L"接口地址已更改，请重新输入密钥。");
    }else if(c.field==1){
        c.models.clear();
        if(!c.input[1].empty())c.clearKey=false;
    }
    if(c.field!=0||!c.clearKey)c.note(L"");
    if(c.field==0||c.field==2)c.resetSoul();
    if(!c.pending.empty()){++providerId;c.pending.clear();c.note(L"");}
}
void Model::providerMessage(const Json& j){
    auto& c=provider;
    auto kind=j["type"].str();
    if(kind=="modelError"&&!providerLoaded){
        // Opening Ask reads the profile before the settings editor exists.
        // Make a read failure actionable rather than leaving a loading view.
        providerLoaded=true;providerReadFailed=true;++configRevision;
    }
    if(kind=="modelConfig"||kind=="modelSaved"){
        bool enabled=j["enabled"].boolean();
        bool tools=enabled&&j["tools"].boolean(true),vision=enabled&&j["vision"].boolean();
        auto base=enabled?j["base"].str():string{};
        auto name=enabled?wide(j["model"].str()):wstring{};
        // A save may rotate the key without changing any visible fields.
        if(kind=="modelSaved"||base!=configuredBase||name!=configuredModel||
            historyTools!=tools||visionEnabled!=vision||!providerLoaded)++configRevision;
        providerLoaded=true;providerReadFailed=false;
        visionEnabled=vision;historyTools=tools;directTextEnabled=enabled&&!j["confirmText"].boolean(true);
        chatVisualPolicy=vision&&tools?j["visual"].str():string{};
        configuredBase=std::move(base);configuredModel=std::move(name);
        if(chatState=="setup"&&!needsModel())chatState.clear();
        if(!visionEnabled)chatImage=false;
        if(sheet!="model")return;
        if(kind=="modelConfig"&&c.loaded)return; // ignore duplicate load callbacks
        c.eraseKey();c=ProviderEdit{};c.loaded=true;
        c.input[0]=wide(j["base"].str());c.input[2]=wide(j["model"].str());c.input[5]=wide(j["soul"].str());
        c.input[3]=std::to_wstring(j["context"].num(32768));c.input[4]=std::to_wstring(j["output"].num(2048));
        c.hasKey=j["hasKey"].boolean();c.enabled=j["enabled"].boolean();
        c.confirmText=j["confirmText"].boolean(true);c.memories=j["memories"].boolean();c.summarize=j["summarize"].boolean();
        c.env=j["env"].boolean();c.tools=j["tools"].boolean(true);
        c.vision=j["vision"].boolean();c.thinking=j["thinking"].boolean();
        for(int n=0;n<6;++n)if(j["effort"].str()==efforts[n])c.effort=n;
        for(int n=0;n<3;++n)if(j["visual"].str()==visualModes[n])c.visual=n;
        for(int n=0;n<4;++n)if(j["quality"].str()==qualityModes[n])c.quality=n;
        if(kind=="modelSaved"){
            providerAction("cancel");tell(configuredModel.empty()?L"已关闭模型 · Ctrl + K 在本机搜索":L"已保存模型配置");
        }else if(c.env)c.note(L"已读取环境变量。保存后优先使用这里的配置。");
    }else if(sheet=="model"&&kind=="modelError"){
        ++providerId;c.pending.clear();c.saving=false;
        if(!c.loaded){c.loaded=true;c.clearKey=true;}
        c.note(wide(j["error"].str()),true);
    }else if(sheet=="model"&&kind=="modelResult"&&j["id"].num(-1)==providerId&&!c.pending.empty()){
        auto operation=std::exchange(c.pending,string{});
        bool ok=j["ok"].boolean();
        auto msg=wide(j["message"].str());
        if(ok&&operation=="list"){
            c.models.clear();c.index=c.offset=0;
            for(auto m:j["models"].list()){
                auto name=wide(m.str());
                if(!name.empty())c.models.push_back(std::move(name));
                if(c.models.size()==2048)break;
            }
            if(!c.models.empty()){
                c.field=-1;c.popup="models";
                msg=L"已获取 "+std::to_wstring(c.models.size())+L" 个模型，可选择或手动填写。";
            }else msg=L"接口未返回模型，可在上方手动填写。";
        }
        c.note(msg.empty()?(ok?L"连接成功":L"连接失败"):msg,!ok);
    }
}
bool Model::memoryMessage(const Json& j){
    auto op=j["op"].str();
    if(op!="memories"&&op!="forget"&&op!="remember"&&op!="clearMemories")return false;
    auto& c=provider;
    if(sheet!="model"||!c.memoryPage){
        if(op=="remember")tell(j["error"].str().empty()?L"偏好已保存在本机":wide(j["error"].str()));
        return true;
    }
    c.memoryBusy=false;
    if(!j["error"].str().empty()){c.note(wide(j["error"].str()),true);repaint();return true;}
    c.notes.clear();
    for(auto row:j["memories"].list())c.notes.emplace_back(row["id"].num(),wide(row["text"].str()));
    if(op!="memories"){
        c.input[6].clear();c.field=-1;c.memoEdit=0;c.memoPage=0;
        c.note(op=="remember"?L"已保存到本机":L"已从本机移除");
    }
    c.memoPage=std::min(c.memoPage,c.notes.empty()?size_t(0):(c.notes.size()-1)/5);repaint();return true;
}
void Model::providerAction(const string& action){
    auto& c=provider;
    if(action=="open"&&sheet=="settings"){
        cancelAsk();chatImage=false;chatPop.clear();playing=false;large=false;
        configReturn=sheet;sheet="model";c.eraseKey();c=ProviderEdit{};
        c.note(L"正在读取本机配置…");composition.clear();selecting=false;pendingHigh=0;loadProvider();
        return;
    }
    if(sheet!="model"||c.saving)return;
    if(action=="memory"&&!c.memoryPage&&!c.soulPage&&c.loaded&&c.pending.empty()&&c.popup.empty()){
        c.memoryPage=c.memoryBusy=true;c.field=-1;c.showKey=false;c.memoPage=0;
        composition.clear();selecting=false;c.note({});chatStore("memories");return;
    }
    if(c.memoryPage){
        auto confirm=std::exchange(c.memoConfirm,int64_t(0));
        if(action=="esc"||action=="cancel"||action=="memoBack"){
            c.memoryPage=false;c.field=-1;composition.clear();selecting=false;pendingHigh=0;
            c.notes.clear();c.memoEdit=0;c.input[6].clear();focus="cfg/memory";
            c.note(L"访问权限和摘要设置在保存模型后生效。");return;
        }
        if(action=="memoToggle"&&c.tools){c.memories=!c.memories;c.memoryChosen=c.memories;return;}
        if(action=="memoSummary"){c.summarize=!c.summarize;c.summaryChosen=c.summarize;return;}
        if(c.memoryBusy)return;
        if(action=="field6"){providerFocus(6);return;}
        if(action=="memoSave"){
            if(!composition.empty()||c.input[6].find_first_not_of(L" \r\n\t")==wstring::npos)return;
            if(c.input[6].size()>512){c.note(L"最多可输入 512 个字符",true);return;}
            c.memoryBusy=true;chatStore("remember","\"id\":"+std::to_string(c.memoEdit)+",\"text\":"+quote(utf(c.input[6])));return;
        }
        c.field=-1;selecting=false;composition.clear();
        if(action=="memoPrev"&&c.memoPage>0)--c.memoPage;
        if(action=="memoNext"&&(c.memoPage+1)*5<c.notes.size())++c.memoPage;
        if(action=="memoReset"){c.input[6].clear();c.memoEdit=0;}
        if(action=="memoClear"){
            if(confirm!=-1){c.memoConfirm=-1;return;}
            c.memoryBusy=true;chatStore("clearMemories");return;
        }
        if(action.starts_with("memoItem")||action.starts_with("memoDrop")){
            auto n=itemIndex(action,8);if(n<0||size_t(n)>=c.notes.size())return;
            auto& [id,body]=c.notes[n];
            if(action.starts_with("memoItem")){c.input[6]=body;c.memoEdit=id;providerFocus(6);}
            else if(confirm!=id)c.memoConfirm=id;
            else{c.memoryBusy=true;chatStore("forget","\"id\":"+std::to_string(id));}
        }
        return;
    }
    if(c.soulPage){
        if(action=="field5"){providerFocus(5);return;}
        if(action=="soulReset"){
            c.input[5].clear();c.soulScroll=0;c.soulFollow=true;providerFocus(5);return;
        }
        if(action=="esc"||action=="cancel"||action=="soulBack")c.input[5]=c.originalSoul;
        else if(action=="soulDone"){
            c.soulEdited|=c.input[5]!=c.originalSoul;
            c.note(L"灵魂设定已更新。点击保存后生效。");
        }
        else return;
        c.originalSoul.clear();c.soulPage=false;c.field=-1;composition.clear();selecting=false;
        focus="cfg/soul";pendingHigh=0;return;
    }
    if(action=="soul"&&c.loaded&&c.pending.empty()&&c.popup.empty()){
        c.soulPage=true;c.originalSoul=c.input[5];c.soulScroll=0;c.soulFollow=true;
        providerFocus(5);return;
    }
    if(action=="esc"&&!c.popup.empty()){
        if(c.popup=="visual"||c.popup=="quality")focus="cfg/"+c.popup;
        c.popup.clear();return;
    }
    if(action=="cancel"||action=="esc"){
        ++providerId;c.eraseKey();c=ProviderEdit{};sheet=configReturn;
        pendingHigh=0;composition.clear();selecting=false;caret=chatDraft.size();focus.clear();return;
    }
    if(!c.loaded){if(action=="retry")loadProvider();return;}
    if(action=="eye"){if(!c.input[1].empty())c.showKey=!c.showKey;return;}
    if(action.starts_with("field")){providerFocus(itemIndex(action,5));return;}
    auto popup=std::exchange(c.popup,string{});
    c.showKey=false;c.field=-1;composition.clear();selecting=false;pendingHigh=0;
    if(action=="dismiss")return;
    if(action=="effort"||action=="models"||action=="visual"||action=="quality"){
        if(popup==action)return;
        if((action=="visual"||action=="quality")&&(!c.vision||!c.tools))return;
        if(action=="quality"&&!c.visual)return;
        if(action=="models"&&c.models.empty()){providerAction("list");return;}
        if(!c.pending.empty()){++providerId;c.pending.clear();c.note(L"");}
        c.popup=action;c.offset=0;
        c.browse(action=="visual"?c.visual:action=="quality"?c.quality:action=="effort"?c.effort:0);
        return;
    }
    if(action.starts_with("choice")){
        int n=itemIndex(action,6);
        if(popup=="models"&&n>=0&&n<int(c.models.size())){
            if(c.input[2]!=c.models[n]){c.resetConfirmation();c.resetSoul();}
            c.input[2]=c.models[n];providerFocus(2);
        }else if(popup=="visual"&&n>=0&&n<3&&c.tools&&c.vision){
            c.visual=n;c.alwaysChosen=n==2;
        }else if(popup=="quality"&&n>=0&&n<4&&c.tools&&c.vision&&c.visual)c.quality=n;
        else if(popup=="effort"&&n>=0&&n<6)c.effort=n;
        else return;
    }else if(action=="remove"){
        c.resetConfirmation();
        c.eraseKey();c.clearKey=true;c.hasKey=false;c.models.clear();
        c.note(L"保存后移除密钥。");
    }else if(action=="enabled")c.enabled=!c.enabled;
    else if(action=="confirmText"){
        c.confirmText=!c.confirmText;
        c.directTextChosen=!c.confirmText;
    }
    else if(action=="tools"){c.tools=!c.tools;c.resetConfirmation();}
    else if(action=="vision"){c.vision=!c.vision;c.resetConfirmation();}
    else if(action=="thinking")c.thinking=!c.thinking;
    else if(action.starts_with("size")){
        int choice=itemIndex(action,4);if(choice<0||choice>=8)return;
        c.input[choice<4?3:4]=std::to_wstring((choice<4?32768:8192)<<(choice%4));
    }else if(action=="save"||action=="list"||action=="test"){
        if(!c.pending.empty())return;
        auto context=c.limit(3),output=c.limit(4);
        auto invalid=[&](int field,const wchar_t* text){providerFocus(field);c.note(text,true);};
        if((c.enabled||action!="save")&&c.input[0].empty())return invalid(0,L"请填写 OpenAI 兼容接口地址。");
        if((c.enabled||action=="test")&&action!="list"&&c.input[2].empty())return invalid(2,L"请先选择或填写模型名称。");
        if(context<4096||context>2000000)return invalid(3,L"上下文长度须在 4096 至 2000000 之间。");
        if(output<128||output>131072||output>context)return invalid(4,L"输出长度须在 128 至 131072 之间，且不超过上下文长度。");
        auto tf=[](bool flag){return flag?"true":"false";};
        string args="\"id\":"+std::to_string(++providerId)+",\"base\":"+quote(utf(c.input[0]))+
            ",\"model\":"+quote(utf(c.input[2]))+",\"enabled\":"+tf(c.enabled)+
            c.confirmationFields(action=="save")+
            ",\"clearKey\":"+tf(c.clearKey&&c.input[1].empty())+",\"tools\":"+tf(c.tools)+
            ",\"vision\":"+tf(c.vision)+",\"thinking\":"+tf(c.thinking)+",\"effort\":"+quote(efforts[c.effort])+
            ",\"context\":"+std::to_string(context)+",\"output\":"+std::to_string(output)+
            ",\"key\":"+quote(utf(c.input[1]));
        if(action=="save"){
            args+=",\"memories\":"+string(tf(c.memories))+",\"memoryChosen\":"+tf(c.memoryChosen)+
                ",\"summarize\":"+tf(c.summarize)+",\"summaryChosen\":"+tf(c.summaryChosen);
            args+=",\"visual\":"+quote(visualModes[c.visual])+",\"quality\":"+quote(qualityModes[c.quality]);
            if(c.visual==2&&c.alwaysChosen&&c.tools&&c.vision)args+=",\"alwaysChosen\":true";
            args+=",\"soul\":"+quote(utf(c.input[5]))+",\"soulEdited\":"+tf(c.soulEdited);
        }
        c.saving=action=="save";c.pending=c.saving?"":action;
        c.note(c.saving?L"正在保存…":action=="list"?L"正在获取模型列表…":L"正在测试连接…");
        send(modelCommand(c.saving?"modelSave":action=="list"?"modelList":"modelTest",args));
        return;
    }
    if(!c.pending.empty()){++providerId;c.pending.clear();c.note(L"");}
}
