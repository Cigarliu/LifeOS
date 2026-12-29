#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

// The same lightweight artwork runs before device initialization. No desktop read,
// bundled media, or persistent timer. Only the band around the playhead moves.
namespace intro {
using Pixel=std::uint32_t;
inline float ramp(float t){return std::clamp(t,0.f,1.f);}
inline float sq(float t){return t*t;}
inline Pixel mix(Pixel a,Pixel b,float f){
    int w=int(ramp(f)*256+.5f);
    auto c=[&](int n){return ((((a>>n)&255)*(256-w)+((b>>n)&255)*w+128)>>8)<<n;};
    return c(16)|c(8)|c(0);
}
inline Pixel wash(float x,float y){
    auto color=mix(mix(0xb4d3fa,0xffe1d6,x),mix(0xb2ecff,0xe4dbff,x),y);
    color=mix(color,0xe0dbff,.74f*ramp(1-sq((x-.48f)*2)-sq((y-.24f)*1.5f)));
    return mix(color,0xf8fbff,.66f*sq(ramp(1-sq((x-.5f)*1.72f)-sq((y-.55f)*1.8f))));
}
struct Art {
    static constexpr int W=256,H=144;
    std::vector<Pixel> sky,base,line;
    int w,h;
    float scale;
    Art(int width,int height):sky(W*H){
        scale=std::clamp(std::min(width/1100.f,height/740.f),.4f,1.75f);
        w=int(840*scale);h=int(112*scale);
        for(int j=0;j<H;++j)for(int i=0;i<W;++i)sky[j*W+i]=wash((i+.5f)/W,(j+.5f)/H);
        base.resize(w*h);
        for(int j=0;j<h;++j)for(int i=0;i<w;++i){
            float x=i+.5f-w*.5f,y=j+.5f-h*.5f;
            auto c=wash(.5f+x/width,.5f+y/height);
            float halo=ramp(1-sq(x/(350*scale))-sq(y/(54*scale)));
            base[j*w+i]=mix(c,0xffffff,.58f*sq(halo));
        }
        line.resize(w*h);
    }
    void render(float ms){
        line=base;
        float entry=1-1/sq(1+ms/165);
        float offset=entry*142+ms*.055f;
        float radius=150+entry*252;
        for(int tick=-90;tick<=65;tick++){
            float x=tick*7.0f+offset, distance=std::abs(x);
            if(distance<40||distance>=radius)continue;
            float strength=ramp((distance-40)/45)*sq(ramp(1-distance/radius));
            float swell=sq(ramp(1-sq((x+radius-ms*.62f)/106)));
            float length=(tick%10==0?26.f:tick%5==0?16.f:9.f)+(11+28*swell)*strength;
            auto ink=mix(0x126df9,0x7f42f2,ramp(.5f+x/380));
            float cx=w*.5f+x*scale,dy=.5f*length*scale,dx=(tick%5==0?1.18f:.82f)*scale;
            for(int i=int(cx-dx-1);i<=int(cx+dx+1);++i){
                float v=strength*ramp(dx+.5f-std::abs(i+.5f-cx));
                for(int j=int(h*.5f-dy-1);j<=int(h*.5f+dy+1);++j){
                    auto& px=line[j*w+i];
                    px=mix(px,ink,v*ramp(dy+.5f-std::abs(j+.5f-h*.5f)));
                }
            }
        }
        // Rounded, overlapping rewind chevrons in the timeline's own colors.
        for(int j=int(h*.24f);j<h*.76f;++j)for(int i=int(w*.45f);i<w*.55f;++i){
            float x=(i+.5f-w*.5f)/scale, y=std::abs((j+.5f-h*.5f)/scale);
            auto coverage=[&](float left){
                float u=x-left;
                float d=std::max(u-22.f,.8f*y-.6f*(u-6.f));
                if((u-6)*.8f+y*.6f<0)d=std::sqrt(sq(u-6)+sq(y));
                if((u-22)*.8f+(y-12)*.6f>0&&y>12)d=std::sqrt(sq(u-22)+sq(y-12));
                return ramp(.5f+(4.6f-d)*scale);
            };
            float a=coverage(-25), b=coverage(-3);
            auto& px=line[j*w+i];
            px=mix(mix(px,0x176ef7,a),mix(0x7851f6,0x4237ca,a),b);
        }
    }
};
}
