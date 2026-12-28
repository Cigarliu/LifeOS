#pragma once
#ifdef __cplusplus
extern "C" {
#endif
void* enc_open(void* device,int width,int height,int hevc,int cq,char* info,int cap);
int enc_frame(void* handle,void* texture,const unsigned char** data,int* len,char* err,int cap);
int enc_flush(void* handle, const unsigned char** data, int* len, char* err, int cap);
void* convert_new(void* device,int w,int h,char* err,int cap);
void* convert_frame(void* ctx,void* bgra,char* err,int cap);
void convert_free(void* ctx);
void enc_close(void* handle);
void* dec_open(void* device,int width,int height,int hevc,char* info,int cap);
int dec_frame(void* handle,const unsigned char* data,int size,unsigned char* nv12_or_null,char* err,int cap);
void dec_close(void* handle);
void* diff_new(void* device,int w,int h,char* err,int cap);
int diff_test(void* ctx,void* frame,char* err,int cap);
void diff_free(void* ctx);
int render(unsigned char* bgra,int w,int h,int phase,int step);
int wgc_probe(void* device,int variant,char* json,int cap);
void* wgc_new(void* device,int w,int h,int variant,char* err,int cap);
int wgc_next(void* ctx,const unsigned char* bgra,int stride,int present,char* err,int cap);
void wgc_free(void* ctx);
#ifdef __cplusplus
}
#endif
