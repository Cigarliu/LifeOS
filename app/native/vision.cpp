// One-shot JPEG encoding on the Ask worker. No file name, metadata, disk
// cache, static COM objects or renderer state crosses this boundary.
#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>

using Microsoft::WRL::ComPtr;

extern "C" UINT vision_jpeg(BYTE* bgr, UINT len, UINT width, UINT height,
                            BYTE* out, UINT capacity) noexcept {
    if (!bgr || !out || !width || !height || width > 2160 || height > 2160 ||
        len != width * height * 3 || !capacity) return 0;

    // Device::open has already initialized COM/MF on this thread. Write to
    // a growable in-memory stream so Stat reports the exact payload size.
    ComPtr<IWICImagingFactory> factory;
    ComPtr<IStream> stream;
    ComPtr<IWICBitmapEncoder> encoder;
    ComPtr<IWICBitmapFrameEncode> frame;
    ComPtr<IPropertyBag2> properties;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&factory))) ||
        FAILED(CreateStreamOnHGlobal(nullptr, TRUE, &stream)) ||
        FAILED(factory->CreateEncoder(GUID_ContainerFormatJpeg, nullptr, &encoder)) ||
        FAILED(encoder->Initialize(stream.Get(), WICBitmapEncoderNoCache)) ||
        FAILED(encoder->CreateNewFrame(&frame, &properties))) return 0;

    if (properties) {
        wchar_t quality[] = L"ImageQuality", sampling[] = L"JpegYCrCbSubsampling";
        PROPBAG2 names[2]{};
        names[0].pstrName = quality;
        names[1].pstrName = sampling;
        VARIANT values[2]{};
        values[0].vt = VT_R4;
        values[0].fltVal = .90f;
        values[1].vt = VT_UI1;
        values[1].bVal = WICJpegYCrCbSubsampling444;
        if (FAILED(properties->Write(2, names, values))) return 0;
    }
    WICPixelFormatGUID format = GUID_WICPixelFormat24bppBGR;
    if (FAILED(frame->Initialize(properties.Get())) ||
        FAILED(frame->SetSize(width, height)) ||
        FAILED(frame->SetPixelFormat(&format)) || format != GUID_WICPixelFormat24bppBGR ||
        FAILED(frame->WritePixels(height, width * 3, len, bgr)) ||
        FAILED(frame->Commit()) || FAILED(encoder->Commit())) return 0;
    STATSTG stat{};
    ULONG bytes = 0;
    if (FAILED(stream->Stat(&stat, STATFLAG_NONAME)) || !stat.cbSize.QuadPart ||
        stat.cbSize.QuadPart > capacity ||
        FAILED(stream->Seek({}, STREAM_SEEK_SET, nullptr)) ||
        FAILED(stream->Read(out, stat.cbSize.LowPart, &bytes)) ||
        bytes != stat.cbSize.LowPart) return 0;
    return bytes;
}
