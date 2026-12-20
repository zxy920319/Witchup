# Local task transport

Run witchup-desktop.exe --local-client-info with redirected stdout before
submitting a new plan. Protocol 1 reports local prerequisites only. Exit 45
identifies an unavailable distribution, WebView2 or Client. No Hub permission
or remote protocol support is implied. Existing handles can still query or
cancel their live host if the installed Client subsequently disappears.

Release builds require a separately approved lowercase SHA-256 at build time
in WITCHUP_DESKTOP_RPC_V1_SHA256 for a signed .local\bin\witchup.exe under
the Windows profile implementing the desktop RPC contract. Leave it unset
until a compatible Client ships. Never substitute a discovery or fixture pin.
Debug builds use the adjacent witchup-client.exe and WITCHUP_CLIENT_SHA256.
The host reopens and pins the executable for use. The launcher supplies the
canonical plan on stdin. Native approval remains with the Desktop user.
