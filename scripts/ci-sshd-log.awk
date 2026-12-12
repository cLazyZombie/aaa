# 입력 문자열을 출력하지 않는다. sshd가 쓴 순서와 사건 종류만 공개한다.
function event(kind) { printf "sshd[%d] %s\n", NR, kind }
/Server listening/                     { event("listening"); next }
/Address already in use/               { event("address-in-use"); next }
/[Pp]ermission denied/                 { event("permission-denied"); next }
/bad ownership or modes/               { event("invalid-file-mode"); next }
/Accepted publickey/                   { event("publickey-accepted"); next }
/Failed publickey/                     { event("publickey-failed"); next }
/Invalid user/                         { event("invalid-user"); next }
/Unable to negotiate/                  { event("negotiation-failed"); next }
/Connection reset/                     { event("reset"); next }
/Connection closed|[Dd]isconnect/      { event("disconnected"); next }
/Received signal/                      { event("signal"); next }
/fatal:/                               { event("fatal"); next }
/error:/                               { event("error"); next }
                                       { event("other") }
END                                    { printf "sshd lines=%d\n", NR }
