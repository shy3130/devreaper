#!/usr/bin/env bash
#
# 创建本机长期代码签名证书（仅个人本地使用）。
#
# 背景：ad-hoc 签名（codesign -s -）的 designated requirement 绑定 cdhash，
# 每次重新编译 App 哈希都变，macOS TCC 就当成新 App 重新弹权限（桌面/文稿等）。
# 改成固定 CN 的自签名证书后，requirement 变成 identifier + certificate root，
# 重建不再改变身份，TCC 授权可跨重建保留。
#
# 用法：
#   bash scripts/setup-local-signing.sh
#   DEVREAPER_SIGN_IDENTITY="My Cert" bash scripts/setup-local-signing.sh
#
set -euo pipefail

IDENTITY="${DEVREAPER_SIGN_IDENTITY:-DevReaper Local Signing}"
CERT_DIR="${DEVREAPER_SIGN_CERT_DIR:-$HOME/.config/devreaper-signing}"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"
P12_PASS="devreaper-local"

mkdir -p -m 700 "$CERT_DIR"
chmod 700 "$CERT_DIR"
# 私钥 / p12 含签名密钥，仅当前用户可读
umask 077

if security find-certificate -c "$IDENTITY" "$KEYCHAIN" >/dev/null 2>&1; then
    echo "==> 证书已存在：$IDENTITY（跳过创建）"
    exit 0
fi

echo "==> 生成自签名代码签名证书：$IDENTITY"
cat > "$CERT_DIR/openssl.cnf" <<'CNF'
[ req ]
distinguished_name = dn
x509_extensions = ext
prompt = no

[ dn ]
CN = __IDENTITY__
O = Local

[ ext ]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = codeSigning
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid:always
CNF
sed -i '' "s|__IDENTITY__|$IDENTITY|g" "$CERT_DIR/openssl.cnf"

openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 3650 \
    -keyout "$CERT_DIR/devreaper.key" -out "$CERT_DIR/devreaper.crt" \
    -config "$CERT_DIR/openssl.cnf"
openssl pkcs12 -export -inkey "$CERT_DIR/devreaper.key" -in "$CERT_DIR/devreaper.crt" \
    -out "$CERT_DIR/devreaper.p12" -name "$IDENTITY" -passout "pass:$P12_PASS"
chmod 600 "$CERT_DIR/devreaper.key" "$CERT_DIR/devreaper.p12"
security import "$CERT_DIR/devreaper.p12" -k "$KEYCHAIN" -P "$P12_PASS" -A

echo "==> 完成。证书保存在：$CERT_DIR"
echo "   当前身份："
security find-certificate -a -c "$IDENTITY" "$KEYCHAIN" 2>/dev/null | head -3 || true

# 可选信任（不阻塞；失败不影响签名与本地运行）
if security add-trusted-cert -r trustRoot -k "$KEYCHAIN" "$CERT_DIR/devreaper.crt" >/dev/null 2>&1; then
    echo "==> 已将该证书设为本地信任"
else
    echo "==> 未修改系统信任设置（不影响本地签名）"
fi
