#include <initializer_list>
// Linked by cargo test only. Exercise the actual production session loop.
#include "../../tools/bench/native/border.h"
struct ProbeStream {
    struct Session {
        bool required=true, reject=false, fail=false, read_error=false;
        int writes=0, reads=0;
        void IsBorderRequired(bool v) {
            ++writes;
            if(fail)throw 1;
            if(!reject) required=v;
        }
        bool IsBorderRequired(){
            ++reads;
            if(read_error) throw 2;
            return required;
        }
    } session;
};
extern "C" int check_session_policy() {
    for (int count : {1,2}) for(int run=0;run<6;run++){
        ProbeStream streams[2]{};
        bool allow=run!=0;
        auto& last=streams[count-1].session;
        last.reject=run==2;
        last.fail=run==3;
        last.read_error=run==4;
        int states[2]{},starts=0;
        bool order=true;
        lifeos::start_sessions(streams,count,allow,states,[&](int i){
            if(i!=starts++)order=false;
            for(int j=0;j<count;++j)if(streams[j].session.writes!=int(allow))order=false;
        });
        if (!order || starts!=count) return 1;
        for(int i=0;i<count;i++){
            bool error=(run==3||run==4)&&i==count-1;
            int expected=error?-1:(!allow||(run==2&&i==count-1))?1:2;
            if(states[i]!=expected)return 2;
            if(streams[i].session.writes!=int(allow))return 3;
        }
        if(count==1&&(states[1]||streams[1].session.writes||streams[1].session.reads))return 4;
    }
    return 0;
}
