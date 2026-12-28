$ErrorActionPreference = 'Stop'
$url = 'https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/1.0.2903.40/microsoft.web.webview2.1.0.2903.40.nupkg'
Invoke-WebRequest $url -OutFile sdk.zip
if ((Get-FileHash sdk.zip).Hash -ne 'ef128016dd1e51c59178c827ed5b8aa3322c57afa8675d930f8109505542ad74') { throw 'WebView2 SDK checksum mismatch' }
Expand-Archive sdk.zip sdk -Force
