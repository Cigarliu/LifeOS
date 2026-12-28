#pragma once
// One decision per application, one property per capture session. Unknown and
// denied states retain the Windows defaults. This code runs only on open.
namespace lifeos {
constexpr int visible = 1, no_request = 2, unreadable = -1;

template<class Streams, class Start>
void start_sessions(Streams& streams, int count, bool permitted, int* states, Start start) {
    if (permitted && states) {
        for (int i=0; i<count; ++i) {
            try {
                streams[i].session.IsBorderRequired(false);
            } catch (...) {
                states[i]=unreadable;
            }
        }
    }
    for (int i=0; i<count; ++i) {
        start(i);
        if (!states || states[i]==unreadable) continue;
        try {
            states[i]=streams[i].session.IsBorderRequired()?visible:no_request;
        } catch (...) {
            states[i]=unreadable;
        }
    }
}
}
