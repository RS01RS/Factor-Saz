#!/usr/bin/env bash
# نصب خودکار سرور «تضمین تراز» روی Ubuntu 22.04 / 24.04
# اجرا:  curl -fsSL https://cdn.jsdelivr.net/gh/RS01RS/Factor-Saz@main/setup.sh | sudo bash
# هیچ رمز یا کلیدی داخل این فایل نیست؛ همه‌چیز موقع اجرا پرسیده می‌شود و فقط روی خود سرور می‌ماند.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
TTY=/dev/tty
say(){ printf '\n\033[1;36m▶ %s\033[0m\n' "$*"; }
ok(){ printf '\033[1;32m✓ %s\033[0m\n' "$*"; }
warn(){ printf '\033[1;33m! %s\033[0m\n' "$*"; }
ask(){ local v; read -r -p "$1: " v < "$TTY"; printf '%s' "${v:-$2}"; }
asks(){ local v; read -r -s -p "$1: " v < "$TTY"; echo > "$TTY"; printf '%s' "$v"; }

[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
grep -qi ubuntu /etc/os-release || warn "این اسکریپت برای Ubuntu نوشته شده"

APP=/var/www/tazmin
IP=$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for(i=1;i<=NF;i++)if($i=="src")print $(i+1)}' | head -1); [ -n "$IP" ] || IP=$(hostname -I | awk '{print $1}')
echo "=============================================="
echo "   نصب سرور تضمین تراز   ·   IP این سرور: $IP"
echo "=============================================="

if [ -f "$APP/tazmin_app/config.php" ]; then
  warn "تضمین تراز قبلاً روی این سرور نصب شده. فقط کد به‌روز می‌شود؛ تنظیمات و اطلاعات دست نمی‌خورد."
  UPDATE=1
else UPDATE=0; fi

if [ "$UPDATE" = 0 ]; then
  DOMAIN=$(ask "آدرس API (مثلاً api.tazmintaraz.ir)" "")
  EMAIL=$(ask "ایمیل برای گواهی SSL (اختیاری)" "")
  ADMIN_PHONE=$(ask "شمارهٔ موبایل مدیر (09…)" "")
  KAVE_KEY=$(asks "کلید API کاوه‌نگار (دیده نمی‌شود)")
  OTP_TPL=$(ask "اسم الگوی کد تأیید در کاوه‌نگار" "tazmintaraz-otp")
  REM_TPL=$(ask "اسم الگوی یادآوری در کاوه‌نگار" "tazmintaraz-remind")
  while :; do ADMIN_PASS=$(asks "رمز پنل مدیریت (حداقل ۱۲ کاراکتر)"); [ ${#ADMIN_PASS} -ge 12 ] && break; warn "کوتاه است"; done
fi
SRC_PASS=$(asks "رمز سورس (همان SRC_PASS گیت‌هاب)")

say "۱/۸ نصب بسته‌ها (چند دقیقه)"
apt-get update -qq
apt-get install -y -qq nginx mariadb-server php-fpm php-cli php-mysql php-curl php-mbstring php-xml php-zip \
  certbot python3-certbot-nginx ufw fail2ban unzip curl openssl cron unattended-upgrades dnsutils >/dev/null
# خواندن خودکار چک (اختیاری؛ اگر نصب نشد بقیهٔ کار ادامه پیدا می‌کند)
if ! command -v tesseract >/dev/null 2>&1 || ! tesseract --list-langs 2>/dev/null | grep -qx fas; then
  timeout 600 apt-get install -y -qq tesseract-ocr tesseract-ocr-fas tesseract-ocr-eng >/dev/null 2>&1 && echo "✓ خوانش خودکار چک (OCR)" || echo "⚠ نصب خوانش چک انجام نشد؛ بعداً دوباره tazmin-update بزن"
fi
PHPV=$(php -r 'echo PHP_MAJOR_VERSION.".".PHP_MINOR_VERSION;')
SOCK=/run/php/php${PHPV}-fpm.sock
ok "PHP $PHPV"
# آپلود عکس در تیکت‌ها و اعلان‌ها
if [ -d /etc/php/$PHPV/fpm/conf.d ]; then printf 'upload_max_filesize = 8M\npost_max_size = 16M\nmax_file_uploads = 8\nexpose_php = Off\ndisplay_errors = Off\nallow_url_include = Off\nsession.use_strict_mode = 1\n' > /etc/php/$PHPV/fpm/conf.d/99-tazmin.ini; systemctl reload php$PHPV-fpm 2>/dev/null || systemctl restart php$PHPV-fpm 2>/dev/null || true; fi

# آماده برای بار زیاد: تنظیم خودکار PHP-FPM و MariaDB بر اساس RAM سرور
RAM=$(awk '/MemTotal/{print int($2/1024)}' /proc/meminfo 2>/dev/null || echo 2048)
MC=$(( (RAM - 600) / 45 )); [ $MC -lt 10 ] && MC=10; [ $MC -gt 300 ] && MC=300
if [ -d /etc/php/$PHPV/fpm/pool.d ]; then
  NEWP=$(printf '[www]\npm = dynamic\npm.max_children = %s\npm.start_servers = %s\npm.min_spare_servers = %s\npm.max_spare_servers = %s\npm.max_requests = 1000\n' $MC $((MC/5+2)) $((MC/10+1)) $((MC/4+2)))
  if [ "$(cat /etc/php/$PHPV/fpm/pool.d/zz-tazmin.conf 2>/dev/null)" != "$NEWP" ]; then echo "$NEWP" > /etc/php/$PHPV/fpm/pool.d/zz-tazmin.conf; php-fpm$PHPV -t >/dev/null 2>&1 && systemctl reload php$PHPV-fpm 2>/dev/null || rm -f /etc/php/$PHPV/fpm/pool.d/zz-tazmin.conf; fi
fi
if [ -d /etc/mysql/mariadb.conf.d ]; then
  BP=$(( RAM * 35 / 100 )); [ $BP -lt 128 ] && BP=128
  NEWM=$(printf '[mysqld]\ninnodb_buffer_pool_size = %sM\nmax_connections = %s\ninnodb_flush_log_at_trx_commit = 2\n' $BP $((MC + 60)))
  if [ "$(cat /etc/mysql/mariadb.conf.d/99-tazmin.cnf 2>/dev/null)" != "$NEWM" ]; then echo "$NEWM" > /etc/mysql/mariadb.conf.d/99-tazmin.cnf; systemctl restart mariadb 2>/dev/null || systemctl restart mysql 2>/dev/null || true; fi
fi
# فشرده‌سازی پاسخ‌ها (همگام‌سازی سریع‌تر روی اینترنت کند) و محدودیت درخواست هر IP
{ for l in 'gzip_vary on;' 'gzip_comp_level 5;' 'gzip_min_length 1024;' 'gzip_proxied any;' 'gzip_types application/json text/plain text/css application/javascript text/javascript image/svg+xml application/xml;' 'limit_req_status 429;'; do
    d=${l%% *}; grep -Eq "^[[:space:]]*$d[[:space:]]" /etc/nginx/nginx.conf || echo "$l"; done
  echo 'limit_req_zone $binary_remote_addr zone=tzapi:20m rate=25r/s;'; } > /etc/nginx/conf.d/tazmin-perf.conf
ok "تنظیم برای بار زیاد (RAM ${RAM}MB، PHP تا $MC همزمان)"

say "۲/۸ دریافت و باز کردن کد سرور"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
# اگر نسخهٔ مشخصی داده شده (TZ_REF)، از آینهٔ jsDelivr همان نسخه گرفته می‌شود (سریع و بدون کش قدیمی)
URLS=()
GHT=$(cat "$APP/tazmin_app/.gh_token" 2>/dev/null || true)
if [ -n "$GHT" ]; then   # مخزن خصوصی: با توکن فقط‌خواندنی که روی خود سرور ذخیره شده
  curl -fsSL --retry 4 --connect-timeout 20 --max-time 400 -H "Authorization: Bearer $GHT" -H "Accept: application/vnd.github.raw" \
    -o "$T/s.enc" "https://api.github.com/repos/RS01RS/Factor-Saz/contents/server.enc?ref=${TZ_REF:-main}" || rm -f "$T/s.enc"
fi
[ -n "${TZ_REF:-}" ] && URLS+=("https://cdn.jsdelivr.net/gh/RS01RS/Factor-Saz@${TZ_REF}/server.enc")
URLS+=("https://raw.githubusercontent.com/RS01RS/Factor-Saz/main/server.enc?t=$(date +%s)" "https://cdn.jsdelivr.net/gh/RS01RS/Factor-Saz@main/server.enc")
for u in "${URLS[@]}"; do
  [ -s "$T/s.enc" ] && break
  rm -f "$T/s.enc"
  curl -fsSL --retry 4 --retry-delay 3 --connect-timeout 20 --max-time 400 -o "$T/s.enc" "$u" && [ -s "$T/s.enc" ] && break || warn "دانلود از یک آینه نشد، آینهٔ بعدی…"
done
if [ ! -s "$T/s.enc" ] && [ -s "$APP/tazmin_app/storage/push/server.enc" ]; then cp "$APP/tazmin_app/storage/push/server.enc" "$T/s.enc"; warn "گیت‌هاب در دسترس نبود؛ کد سرور از نسخهٔ ارسال‌شده به خود سرور برداشته شد"; fi
SD=$(dirname "$(readlink -f "$0" 2>/dev/null || echo .)"); if [ ! -s "$T/s.enc" ] && [ -s "$SD/server.enc" ]; then cp "$SD/server.enc" "$T/s.enc"; warn "اینترنت گیت‌هاب در دسترس نبود؛ کد سرور از فایل server.enc کنار همین اسکریپت برداشته شد"; fi
[ -s "$T/s.enc" ] || { echo "دانلود کد سرور انجام نشد (اینترنت سرور را چک کن)"; exit 1; }
printf '%s' "$SRC_PASS" > "$T/p"; chmod 600 "$T/p"
openssl enc -d -aes-256-cbc -pbkdf2 -iter 200000 -in "$T/s.enc" -out "$T/s.zip" -pass file:"$T/p" 2>/dev/null || { echo "رمز سورس اشتباه است"; exit 1; }
rm -f "$T/p"; unzip -q "$T/s.zip" -d "$T/x"
# نسخه‌ای از کد سرور و اسکریپت نصب برای «بستهٔ کامل» روزانه (تا بازیابی بدون گیت‌هاب هم ممکن باشد)
mkdir -p /var/lib/tazmin && cp -f "$T/s.enc" /var/lib/tazmin/server.enc && cp -f "$(readlink -f "$0" 2>/dev/null || echo "$0")" /var/lib/tazmin/setup.sh 2>/dev/null; chgrp www-data /var/lib/tazmin /var/lib/tazmin/* 2>/dev/null; chmod 750 /var/lib/tazmin; chmod 640 /var/lib/tazmin/* 2>/dev/null || true
# پیش از جایگزینی: اگر حتی یک فایل خطای نحوی داشت، نصب نمی‌شود و نسخهٔ فعلی دست نمی‌خورد
if command -v php >/dev/null 2>&1; then
  BAD=$(find "$T/x" -name '*.php' -print0 | xargs -0 -n1 php -l 2>&1 | grep -v '^No syntax errors' | grep -v '^$' | head -3 || true)
  [ -z "$BAD" ] || { echo "کد سرور تازه خطا دارد؛ نصب نشد و نسخهٔ فعلی سالم ماند: $BAD"; exit 1; }
fi
mkdir -p "$APP/tazmin_app" "$APP/public_api"
cp -a "$T/x/app/." "$APP/tazmin_app/"
if [ "$UPDATE" = 0 ]; then
  PANEL="panel-$(openssl rand -hex 4)"
  mkdir -p "$APP/public_api/$PANEL"
  cp "$T/x/public_api/index.php" "$APP/public_api/index.php"
  cp "$T/x/public_api/admin/index.php" "$APP/public_api/$PANEL/index.php"
  echo "$PANEL" > "$APP/tazmin_app/.panel"
else
  PANEL=$(cat "$APP/tazmin_app/.panel"); DOMAIN=$(cat "$APP/tazmin_app/.domain" 2>/dev/null || echo "")
fi
ok "کد در $APP"

if [ "$UPDATE" = 0 ]; then
  say "۳/۸ دیتابیس"
  DBP=$(openssl rand -hex 20)
  mysql -e "CREATE DATABASE IF NOT EXISTS tazmin CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
            CREATE USER IF NOT EXISTS 'tazmin'@'localhost' IDENTIFIED BY '$DBP';
            ALTER USER 'tazmin'@'localhost' IDENTIFIED BY '$DBP';
            GRANT ALL ON tazmin.* TO 'tazmin'@'localhost'; FLUSH PRIVILEGES;"
  ok "دیتابیس tazmin"

  say "۴/۸ تنظیمات و کلیدها"
  HASH=$(ADMIN_PASS="$ADMIN_PASS" php -r 'echo password_hash(getenv("ADMIN_PASS"), defined("PASSWORD_ARGON2ID")?PASSWORD_ARGON2ID:PASSWORD_BCRYPT);')
  C_DBP="$DBP" C_KEY="$KAVE_KEY" C_OTP="$OTP_TPL" C_REM="$REM_TPL" C_HASH="$HASH" C_PHONE="$ADMIN_PHONE" \
  C_S1=$(openssl rand -hex 32) C_S2=$(openssl rand -hex 32) C_S3=$(openssl rand -hex 32) C_S4=$(openssl rand -hex 32) \
  python3 - "$APP/tazmin_app/config.sample.php" "$APP/tazmin_app/config.php" <<'PY'
import sys,re,os
E=os.environ
s=open(sys.argv[1],encoding='utf-8').read()
def put(key,val):
    global s
    val=val.replace('\\','\\\\').replace("'","\\'")
    s=re.compile(r"('"+re.escape(key)+r"'\s*=>\s*)'[^']*'").sub(lambda m:m.group(1)+"'"+val+"'",s,count=1)
put('dsn','mysql:host=localhost;dbname=tazmin;charset=utf8mb4'); put('user','tazmin'); put('pass',E['C_DBP'])
put('secret',E['C_S1']); put('master_key',E['C_S2'])
put('provider','kavenegar'); put('api_key',E['C_KEY']); put('template',E['C_OTP']); put('reminder_template',E['C_REM'])
put('pass_hash',E['C_HASH']); put('phone',E['C_PHONE'])
put('url',''); put('token',E['C_S3']); put('key',E['C_S4'])
open(sys.argv[2],'w',encoding='utf-8').write(s)
PY
  unset KAVE_KEY ADMIN_PASS HASH DBP
  echo "$DOMAIN" > "$APP/tazmin_app/.domain"
  ok "config.php ساخته شد"
fi
chown -R www-data:www-data "$APP"; chmod 750 "$APP/tazmin_app"; chmod 600 "$APP/tazmin_app/config.php"
[ -d "$APP/tazmin_app/keys" ] && chmod 700 "$APP/tazmin_app/keys" && chmod 600 "$APP/tazmin_app/keys/"*
runuser -u www-data -- php "$APP/tazmin_app/install.php" migrate

say "۵/۸ وب‌سرور"
# تنظیمات قدیمی که به گواهی حذف‌شده اشاره می‌کنند، از نو ساخته می‌شوند
[ -n "${EXTRA_KEEP:-}" ] || rm -f /etc/nginx/sites-enabled/tazmin-extra
# بدنهٔ مشترک (برای دامنهٔ اصلی و دامنه‌های اضافه)
cat > /etc/nginx/snippets/tazmin-body.conf <<NG
    root $APP/public_api; index index.php;
    client_max_body_size 30m;
    server_tokens off;
    add_header X-Content-Type-Options nosniff always;
    add_header X-Frame-Options DENY always;
    add_header Referrer-Policy strict-origin-when-cross-origin always;
    add_header Strict-Transport-Security "max-age=31536000" always;
    location ~ /\. { deny all; }
    location ~* \.(sql|bak|old|orig|swp|env|log|ini|sh|zip|tar|gz|pem|key|jks)\$ { deny all; }
    location /$PANEL/ { try_files \$uri /$PANEL/index.php\$is_args\$args; }
    location /app/ { index index.html; try_files \$uri \$uri/ /index.php\$is_args\$args; add_header Cache-Control "no-cache" always; add_header X-Content-Type-Options nosniff always; add_header X-Frame-Options DENY always; add_header Referrer-Policy strict-origin-when-cross-origin always; add_header Strict-Transport-Security "max-age=31536000" always; add_header Content-Security-Policy "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; connect-src 'self' https://api.tazmintaraz.ir https://api.tazminhesabdari.ir https://api.taraztazmin.ir; media-src 'self' blob: data:; worker-src 'self' blob:; frame-src 'self' blob: data:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'" always; }
    location / { try_files \$uri /index.php\$is_args\$args; }
    location ~ \.php\$ {
        include snippets/fastcgi-php.conf;
        limit_req zone=tzapi burst=80 nodelay;
        fastcgi_pass unix:$SOCK;
        fastcgi_param HTTP_AUTHORIZATION \$http_authorization;
        fastcgi_read_timeout 120;
    }
NG
cat > /etc/nginx/sites-available/tazmin <<NG
server {
    listen 80; listen [::]:80;
    server_name ${DOMAIN:-_} $IP;
    include snippets/tazmin-body.conf;
}
NG
EXTRA=$( { cat "$APP/tazmin_app/.domains" 2>/dev/null || true; } | tr -s ' \n' '\n' | grep -vx "${DOMAIN:-__none__}" | tr '\n' ' ' | sed 's/^ *//;s/ *$//' || true)
if [ -n "$EXTRA" ]; then
cat > /etc/nginx/sites-available/tazmin-extra <<NG
server {
    listen 80; listen [::]:80;
    server_name $EXTRA;
    include snippets/tazmin-body.conf;
}
NG
ln -sf /etc/nginx/sites-available/tazmin-extra /etc/nginx/sites-enabled/tazmin-extra
fi
ln -sf /etc/nginx/sites-available/tazmin /etc/nginx/sites-enabled/tazmin
rm -f /etc/nginx/sites-enabled/default
# گواهی SSL قبلی را دوباره روی تنظیمات تازه می‌نشاند (به‌روزرسانی نباید HTTPS را خراب کند)
if [ -n "${DOMAIN:-}" ] && [ -d "/etc/letsencrypt/live/$DOMAIN" ]; then
  certbot install --nginx --cert-name "$DOMAIN" --redirect --non-interactive >/dev/null 2>&1 && ok "SSL حفظ شد" || warn "نصب دوبارهٔ SSL انجام نشد؛ بزن: sudo tazmin-ssl $DOMAIN"
fi
if [ -n "${EXTRA:-}" ] && [ -d /etc/letsencrypt/live/tazmin-extra ]; then
  certbot install --nginx --cert-name tazmin-extra --redirect --non-interactive >/dev/null 2>&1 && ok "SSL دامنه‌های اضافه حفظ شد" || warn "SSL دامنه‌های اضافه: بزن sudo tazmin-domains"
fi
nginx -t -q && systemctl reload nginx
ok "nginx"

say "۶/۸ کارهای زمان‌دار (پیامک‌های یادآوری و پشتیبان شبانه)"
cat > /etc/cron.d/tazmin <<CR
* * * * * www-data php $APP/tazmin_app/cron.php sms >/dev/null 2>&1
*/5 * * * * www-data php $APP/tazmin_app/cron.php health >/dev/null 2>&1
17 * * * * www-data php $APP/tazmin_app/cron.php cleanup >/dev/null 2>&1
30 3 * * * www-data php $APP/tazmin_app/cron.php nightly >/dev/null 2>&1
41 * * * * www-data php $APP/tazmin_app/cron.php apk >/dev/null 2>&1
7 * * * * www-data nice -n 19 ionice -c3 php $APP/tazmin_app/cron.php balebk >/dev/null 2>&1
*/5 * * * * www-data nice -n 19 ionice -c3 php $APP/tazmin_app/cron.php hostsync >/dev/null 2>&1
*/10 * * * * www-data nice -n 19 ionice -c3 php $APP/tazmin_app/cron.php pkg tick >/dev/null 2>&1
CR
chmod 644 /etc/cron.d/tazmin
ok "cron"
( runuser -u www-data -- php "$APP/tazmin_app/cron.php" apk >/dev/null 2>&1 & )   # فایل نصبی برنامه روی سرور (پس‌زمینه)

say "۷/۸ امنیت (فایروال، ضد حدس رمز، به‌روزرسانی خودکار امنیتی)"
ufw allow OpenSSH >/dev/null; ufw allow 'Nginx Full' >/dev/null; ufw --force enable >/dev/null
systemctl enable --now fail2ban >/dev/null 2>&1 || true
dpkg-reconfigure -f noninteractive unattended-upgrades >/dev/null 2>&1 || true
ok "ufw + fail2ban"

# گواهی SSL: اگر دامنه به همین سرور اشاره کند همین حالا، وگرنه بعداً با دستور tazmin-ssl
cat > /usr/local/bin/tazmin-ssl <<'SS'
#!/usr/bin/env bash
D=$(cat /var/www/tazmin/tazmin_app/.domain 2>/dev/null); [ -n "$1" ] && D="$1"
[ -n "$D" ] || { echo "استفاده: tazmin-ssl api.tazmintaraz.ir"; exit 1; }
echo "$D" | grep -Eq '^[a-z0-9.-]+\.[a-z]{2,}$' || { echo "✗ نام دامنه نامعتبر: $D"; exit 1; }
IP=$(ip -4 route get 1.1.1.1 | awk '{for(i=1;i<=NF;i++)if($i=="src")print $(i+1)}' | head -1); PUB=$(curl -fsS4 --max-time 8 https://api.ipify.org 2>/dev/null); R=$(dig +short A "$D" | tail -1)
[ "$R" = "$IP" ] || [ "$R" = "$PUB" ] || [ -d "/etc/letsencrypt/live/$D" ] || { echo "✗ $D هنوز به $IP اشاره نمی‌کند (الان: ${R:-هیچ}). رکورد A را بساز و چند دقیقه بعد دوباره بزن."; exit 1; }
sed -i "s/server_name [^;]*;/server_name $D $IP;/" /etc/nginx/sites-available/tazmin && nginx -t -q && systemctl reload nginx
certbot --nginx -d "$D" --non-interactive --agree-tos --register-unsafely-without-email --redirect && echo "$D" > /var/www/tazmin/tazmin_app/.domain && echo "✓ SSL فعال شد: https://$D/v1/ping"
SS
chmod 755 /usr/local/bin/tazmin-ssl
cat > /usr/local/bin/tazmin-domains <<'DM'
#!/usr/bin/env bash
# دامنه‌های اضافه (مثلاً دامنهٔ جدید برند) کنار دامنهٔ فعلی؛ هر دو همزمان کار می‌کنند
# استفاده: sudo tazmin-domains api.tazmintaraz.ir app.tazmintaraz.ir tazmintaraz.ir www.tazmintaraz.ir
F=/var/www/tazmin/tazmin_app/.domains
IP=$(ip -4 route get 1.1.1.1 | awk '{for(i=1;i<=NF;i++)if($i=="src")print $(i+1)}' | head -1); PUB=$(curl -fsS4 --max-time 8 https://api.ipify.org 2>/dev/null)
L=$(cat "$F" 2>/dev/null || true)
for d in "$@"; do d=$(echo "$d" | tr 'A-Z' 'a-z'); echo "$d" | grep -Eq '^[a-z0-9.-]+\.[a-z]{2,}$' || { echo "✗ نامعتبر: $d"; continue; }; L="$L $d"; done
MAIN=$(cat /var/www/tazmin/tazmin_app/.domain 2>/dev/null || true)
OK=""; for d in $(echo $L | tr ' ' '\n' | sort -u); do [ "$d" = "$MAIN" ] && continue; R=$(dig +short A "$d" | tail -1)
  if [ "$R" = "$IP" ] || [ "$R" = "$PUB" ]; then OK="$OK $d"; echo "✓ $d"; else echo "✗ $d هنوز به این سرور اشاره نمی‌کند (الان: ${R:-هیچ})"; fi; done
OK=$(echo $OK); [ -n "$OK" ] || { echo "هیچ دامنهٔ آماده‌ای نیست. رکورد A بساز و چند دقیقه بعد دوباره بزن."; exit 1; }
echo "$OK" > "$F"
printf 'server {\n    listen 80; listen [::]:80;\n    server_name %s;\n    include snippets/tazmin-body.conf;\n}\n' "$OK" > /etc/nginx/sites-available/tazmin-extra
ln -sf /etc/nginx/sites-available/tazmin-extra /etc/nginx/sites-enabled/tazmin-extra
nginx -t -q && systemctl reload nginx || { echo "✗ خطای nginx"; exit 1; }
A=(); for d in $OK; do A+=(-d "$d"); done
certbot --nginx --cert-name tazmin-extra --expand "${A[@]}" --non-interactive --agree-tos --register-unsafely-without-email --redirect >/dev/null 2>&1 \
  && { echo "✓ SSL فعال شد:"; for d in $OK; do echo "   https://$d"; done; } || echo "✗ گرفتن SSL نشد. چند دقیقه بعد دوباره بزن: sudo tazmin-domains"
DM
chmod 755 /usr/local/bin/tazmin-domains
cat > /usr/local/bin/tazmin-update <<'UP'
#!/usr/bin/env bash
# به‌روزرسانی سرور: اول از گیت‌هاب؛ اگر نشد، از نسخه‌ای که GitHub Actions مستقیم به خود سرور فرستاده (storage/push)
PUSH=/var/www/tazmin/tazmin_app/storage/push
GHT=$(sudo cat /var/www/tazmin/tazmin_app/.gh_token 2>/dev/null); H=(); [ -n "$GHT" ] && H=(-H "Authorization: Bearer $GHT")
R=$(curl -fsS --max-time 30 "${H[@]}" https://api.github.com/repos/RS01RS/Factor-Saz/commits/main 2>/dev/null | grep -m1 '"sha"' | cut -d'"' -f4)
T=$(mktemp)
if [ -n "$GHT" ]; then curl -fsSL --retry 4 --max-time 300 "${H[@]}" -H "Accept: application/vnd.github.raw" -o "$T" "https://api.github.com/repos/RS01RS/Factor-Saz/contents/setup.sh?ref=${R:-main}" || : > "$T"; fi
[ -s "$T" ] || curl -fsSL --retry 3 --max-time 300 -o "$T" "https://cdn.jsdelivr.net/gh/RS01RS/Factor-Saz@${R:-main}/setup.sh" || : > "$T"
if ! head -1 "$T" | grep -q '^#!'; then
  if sudo test -s "$PUSH/setup.sh"; then echo "↪ گیت‌هاب در دسترس نبود؛ از نسخهٔ ارسال‌شده به خود سرور استفاده می‌شود"; sudo cp "$PUSH/setup.sh" "$T"; R=""
  else echo "دانلود نصب‌کننده نشد (اینترنت بین‌المللی سرور). چند دقیقه بعد دوباره بزن."; rm -f "$T"; exit 1; fi
fi
sudo TZ_REF="$R" bash "$T"; rc=$?; rm -f "$T"; exit $rc
UP
cat > /usr/local/bin/tazmin-github-token <<'GT'
#!/usr/bin/env bash
# توکن فقط‌خواندنی گیت‌هاب (برای وقتی مخزن خصوصی است). روی خود سرور می‌ماند و جایی فرستاده نمی‌شود.
read -rsp "توکن گیت‌هاب را بچسبان و Enter بزن: " TK; echo
[ -n "$TK" ] || { echo "خالی بود"; exit 1; }
F=/var/www/tazmin/tazmin_app/.gh_token; printf '%s' "$TK" | sudo tee "$F" >/dev/null; sudo chown www-data:www-data "$F"; sudo chmod 600 "$F"
C=$(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $TK" https://api.github.com/repos/RS01RS/Factor-Saz)
[ "$C" = 200 ] && echo "✓ توکن کار می‌کند" || echo "✗ گیت‌هاب توکن را قبول نکرد (کد $C)"
GT
cat > /usr/local/bin/tazmin-apk <<'AP'
#!/usr/bin/env bash
# همین حالا آخرین نسخهٔ برنامه را از گیت‌هاب روی سرور بگذار
# بدون --force فقط اگر نسخهٔ تازه‌تری باشد دانلود می‌کند؛ با --force دوباره دانلود می‌کند
F=""; [ "${1:-}" = "--force" ] && F="force"
runuser -u www-data -- php /var/www/tazmin/tazmin_app/cron.php apk $F
AP
cat > /usr/local/bin/tazmin-sms-template <<'ST'
#!/usr/bin/env bash
# نام قالب (الگوی) پیامک یادآوری مشتری در کاوه‌نگار را روی سرور ثبت می‌کند
CF=/var/www/tazmin/tazmin_app/config.php
[ -f "$CF" ] || { echo "config.php پیدا نشد"; exit 1; }
CUR=$(sudo php -r '$c=require "'"$CF"'"; echo $c["sms"]["reminder_template"]??"";' 2>/dev/null)
echo "قالب فعلی یادآوری: ${CUR:-(خالی)}"
read -rp "نام قالب یادآوری در کاوه‌نگار را بنویس و Enter بزن: " T
T=$(printf '%s' "$T" | tr -cd 'A-Za-z0-9_-')
[ -n "$T" ] || { echo "خالی بود؛ چیزی عوض نشد"; exit 1; }
sudo python3 - "$CF" "$T" <<'PY'
import re,sys
p,t=sys.argv[1],sys.argv[2];s=open(p,encoding='utf-8').read()
s2,n=re.subn(r"('reminder_template'\s*=>\s*)'[^']*'",lambda m:m.group(1)+"'"+t+"'",s,count=1)
if not n:
    s2,n=re.subn(r"('template'\s*=>\s*'[^']*',)",lambda m:m.group(1)+"\n        'reminder_template' => '"+t+"',",s,count=1)
open(p,'w',encoding='utf-8').write(s2);print('✓ ذخیره شد' if n else '✗ جای قالب در config.php پیدا نشد')
PY
echo "حالا در پنل مدیریت ← پیامک‌ها ← «ارسال یادآوری آزمایشی» را بزن."
ST
chmod 755 /usr/local/bin/tazmin-sms-template
cat > /usr/local/bin/tazmin-admin-pass <<'APW'
#!/usr/bin/env bash
# عوض کردن رمز، نام کاربری یا شمارهٔ مدیر پنل (روی خود سرور)
CF=/var/www/tazmin/tazmin_app/config.php
[ -f "$CF" ] || { echo "config.php پیدا نشد"; exit 1; }
U=$(sudo php -r '$c=require "'"$CF"'"; echo $c["admin"]["user"]??"admin";'); PH=$(sudo php -r '$c=require "'"$CF"'"; echo $c["admin"]["phone"]??"";')
echo "نام کاربری فعلی: $U   ·   شمارهٔ مدیر: $PH"
read -rp "نام کاربری جدید (Enter = بدون تغییر): " NU
read -rp "شمارهٔ موبایل مدیر جدید (Enter = بدون تغییر): " NP
while :; do read -rsp "رمز جدید پنل (حداقل ۱۲ کاراکتر؛ Enter = بدون تغییر): " P1; echo; [ -z "$P1" ] && break; read -rsp "تکرار رمز: " P2; echo; [ "$P1" = "$P2" ] && [ ${#P1} -ge 12 ] && break; echo "یکسان نبود یا کوتاه بود؛ دوباره."; done
H=""; [ -n "$P1" ] && H=$(P="$P1" php -r 'echo password_hash(getenv("P"), defined("PASSWORD_ARGON2ID")?PASSWORD_ARGON2ID:PASSWORD_BCRYPT);')
sudo NU="$NU" NP="$NP" H="$H" python3 - "$CF" <<'PY'
import os,re,sys
p=sys.argv[1];s=open(p,encoding='utf-8').read()
def setk(s,k,v):
    return re.sub(r"('"+k+r"'\s*=>\s*)'[^']*'",lambda m:m.group(1)+"'"+v.replace("'","")+"'",s,count=1)
a=s.find("'admin'");head,tail=s[:a],s[a:]
if os.environ.get('NU'):tail=setk(tail,'user',os.environ['NU'])
if os.environ.get('NP'):tail=setk(tail,'phone',os.environ['NP'])
if os.environ.get('H'):tail=setk(tail,'pass_hash',os.environ['H'])
open(p,'w',encoding='utf-8').write(head+tail);print('✓ ذخیره شد')
PY
unset P1 P2 H
APW
cat > /usr/local/bin/tazmin-info <<'INF'
#!/usr/bin/env bash
# خلاصهٔ وضعیت سرور؛ با --secrets رمزها و کلیدها را هم (فقط روی همین سرور) نشان می‌دهد
APP=/var/www/tazmin; CF=$APP/tazmin_app/config.php
D=$(cat $APP/tazmin_app/.domain 2>/dev/null); P=$(sudo cat $APP/tazmin_app/.panel 2>/dev/null)
echo "================ تضمین تراز ================"
echo "دامنهٔ اصلی:        ${D:-—}"
echo "دامنه‌های اضافه:    $(cat $APP/tazmin_app/.domains 2>/dev/null | tr '\n' ' ')"
echo "آدرس پنل مدیریت:    https://${D}/${P}/"
sudo php -r '$c=require "'"$CF"'";
 echo "نام کاربری پنل:     ".($c["admin"]["user"]??"")."\n";
 echo "شمارهٔ مدیر:         ".($c["admin"]["phone"]??"")."\n";
 echo "دیتابیس:            ".($c["db"]["dsn"]??"")."  کاربر: ".($c["db"]["user"]??"")."\n";
 echo "سامانهٔ پیامک:       ".($c["sms"]["provider"]??"")."  الگوی ورود: ".($c["sms"]["template"]??"")."  الگوی یادآوری: ".(($c["sms"]["reminder_template"]??"")?:"(خالی)")."\n";
 echo "اجرای پلن‌ها:        ".(!empty($c["enforce_plans"])?"روشن":"خاموش (همه چیز باز)")."\n";
 if (in_array("--secrets",$argv)) { echo "\n------ محرمانه (در چت یا جای عمومی نفرست) ------\n";
   echo "رمز دیتابیس:        ".($c["db"]["pass"]??"")."\n"; echo "کلید API پیامک:     ".($c["sms"]["api_key"]??"")."\n";
   echo "secret:             ".($c["secret"]??"")."\nmaster_key:         ".($c["master_key"]??"")."\n";
   $hk=$c["offsite"]["key"]??""; $hf=dirname($argv[1] ?? "")."/storage/hosts.enc"; if (is_file("'"$APP"'/tazmin_app/storage/hosts.enc")) { $raw=base64_decode((string)file_get_contents("'"$APP"'/tazmin_app/storage/hosts.enc"),true); $n=SODIUM_CRYPTO_AEAD_XCHACHA20POLY1305_IETF_NPUBBYTES; $p=$raw?sodium_crypto_aead_xchacha20poly1305_ietf_decrypt(substr($raw,$n),"tzk",substr($raw,0,$n),hex2bin($c["master_key"])):false; $j=$p?json_decode($p,true):null; if (!empty($j["offsite"]["key"])) $hk=$j["offsite"]["key"]; }
   echo "کلید رمز پشتیبان‌ها: ".$hk."\n";
   echo "(رمز پنل به‌صورت هش ذخیره است و قابل نمایش نیست؛ برای عوض کردنش: sudo tazmin-admin-pass)\n"; }' -- "$@"
echo "--------------------------------------------"
echo "نسخهٔ برنامه روی سرور: $(curl -s -m 8 https://${D}/v1/app/latest | grep -o '"tag":"[^"]*"' | head -1)"
CL=$(cat $APP/tazmin_app/storage/sms_cron 2>/dev/null); [ -n "$CL" ] && echo "آخرین اجرای ارسال پیامک: $(( ( $(date +%s) - CL ) / 60 )) دقیقه پیش" || echo "آخرین اجرای ارسال پیامک: هرگز"
echo "nginx: $(systemctl is-active nginx)   php-fpm: $(systemctl is-active 'php*-fpm' 2>/dev/null | head -1)   mysql: $(systemctl is-active mysql 2>/dev/null || systemctl is-active mariadb)"
echo "فضای دیسک: $(df -h / | awk 'NR==2{print $4" آزاد از "$2}')"
INF
cat > /usr/local/bin/tazmin-check <<'CHK'
#!/usr/bin/env bash
# عیب‌یابی سریع همهٔ بخش‌ها
APP=/var/www/tazmin; D=$(cat $APP/tazmin_app/.domain 2>/dev/null); P=$(sudo cat $APP/tazmin_app/.panel 2>/dev/null)
echo "== بررسی تنظیمات برنامه =="; sudo runuser -u www-data -- php $APP/tazmin_app/install.php check
echo "== وب‌سرور =="; sudo nginx -t 2>&1 | tail -1
for s in nginx mysql mariadb; do systemctl list-unit-files | grep -q "^$s" && echo "$s: $(systemctl is-active $s)"; done
echo "php-fpm: $(systemctl is-active $(systemctl list-units --type=service --all | grep -o 'php[0-9.]*-fpm' | head -1))"
echo "== آزمایش آدرس‌ها =="
for u in "https://$D/v1/ping" "https://$D/v1/app/latest" "https://$D/app/" "https://$D/$P/"; do printf '%s  ' "$(curl -s -o /dev/null -m 12 -w '%{http_code}' "$u")"; echo "$u" | sed "s#$P#<پنل>#"; done
echo "== گواهی SSL =="; echo | openssl s_client -servername "$D" -connect "$D:443" 2>/dev/null | openssl x509 -noout -enddate 2>/dev/null || echo "خوانده نشد"
echo "== دسترسی به گیت‌هاب (برای به‌روزرسانی) =="; for u in https://api.github.com https://raw.githubusercontent.com https://cdn.jsdelivr.net; do echo "$(curl -s -o /dev/null -m 12 -w '%{http_code}' $u)  $u"; done
echo "== ایمیل =="; if [ -f /etc/tazmin-mail.conf ]; then echo "postfix: $(systemctl is-active postfix) · opendkim: $(systemctl is-active opendkim) · صف: $(mailq 2>/dev/null | tail -1)"; else echo "راه‌اندازی نشده (sudo tazmin-mail)"; fi
echo "== آخرین خطاهای وب‌سرور و PHP =="; sudo tail -n 8 /var/log/nginx/error.log 2>/dev/null; sudo sh -c 'tail -n 8 /var/log/php*-fpm.log' 2>/dev/null
CHK
cat > /usr/local/bin/tazmin-backup <<'BK'
#!/usr/bin/env bash
# پشتیبان کامل سرور برای انتقال یا بازگردانی: دیتابیس + config.php + کلیدها + فایل‌ها، رمزدار
# استفاده: sudo tazmin-backup            (فایل در /root ساخته می‌شود)
#          sudo tazmin-backup /مسیر/دلخواه
set -e; [ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
APP=/var/www/tazmin; OUT=${1:-/root}; TS=$(date +%Y%m%d-%H%M); T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
read -r -s -p "یک رمز برای این پشتیبان بگذار (حداقل ۸ حرف): " P1 </dev/tty; echo; read -r -s -p "تکرار رمز: " P2 </dev/tty; echo
[ "$P1" = "$P2" ] && [ ${#P1} -ge 8 ] || { echo "✗ رمزها یکی نیستند یا کوتاه است"; exit 1; }
echo "⏳ پشتیبان دیتابیس…"; mysqldump --single-transaction --routines --triggers --default-character-set=utf8mb4 tazmin > "$T/db.sql"
echo "⏳ فایل‌ها، تنظیمات و کلیدها…"; cd "$APP"
L=""; for f in tazmin_app/config.php tazmin_app/keys tazmin_app/storage tazmin_app/.domain tazmin_app/.domains tazmin_app/.panel tazmin_app/.gh_token; do [ -e "$f" ] && L="$L $f"; done
tar czf "$T/files.tgz" $L
echo "tazmin-full v1 $(date -u +%FT%TZ) $(hostname)" > "$T/INFO"
tar czf "$T/all.tgz" -C "$T" INFO db.sql files.tgz
printf '%s' "$P1" > "$T/p"; chmod 600 "$T/p"; F="$OUT/tazmin-full-$TS.enc"
openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt -in "$T/all.tgz" -out "$F" -pass file:"$T/p"; chmod 600 "$F"
echo "✓ آماده شد: $F  ($(du -h "$F" | cut -f1))"
echo "   این فایل را از سرور بردار (مثلاً با WinSCP) و جای امن نگه دار. رمزش را فراموش نکن؛ بدون رمز باز نمی‌شود."
BK
cat > /usr/local/bin/tazmin-restore <<'RS'
#!/usr/bin/env bash
# بازگردانی پشتیبان کامل روی سرور تازه (اول setup.sh را اجرا کن، بعد این را)
# استفاده: sudo tazmin-restore /root/tazmin-full-XXXX.enc
set -e; [ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
F="$1"; [ -s "$F" ] || { echo "استفاده: sudo tazmin-restore /مسیر/tazmin-full-....enc"; exit 1; }
APP=/var/www/tazmin; [ -d "$APP/tazmin_app" ] || { echo "✗ اول برنامه را با setup.sh نصب کن"; exit 1; }
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
read -r -s -p "رمز پشتیبان: " PW </dev/tty; echo; printf '%s' "$PW" > "$T/p"; chmod 600 "$T/p"
openssl enc -d -aes-256-cbc -pbkdf2 -iter 200000 -in "$F" -out "$T/all.tgz" -pass file:"$T/p" 2>/dev/null || { echo "✗ رمز اشتباه است یا فایل خراب است"; exit 1; }
tar xzf "$T/all.tgz" -C "$T"; grep -q '^tazmin-full' "$T/INFO" || { echo "✗ این فایل پشتیبان کامل تضمین تراز نیست"; exit 1; }
echo "پشتیبان: $(cat "$T/INFO")"; read -r -p "اطلاعات فعلی این سرور با پشتیبان جایگزین شود؟ (yes/no) " OK </dev/tty; [ "$OK" = "yes" ] || { echo "لغو شد"; exit 1; }
echo "⏳ فایل‌ها و تنظیمات…"; cp -a "$APP/tazmin_app/config.php" "$T/config.new.php" 2>/dev/null || true
NEWP=$(cat "$APP/tazmin_app/.panel" 2>/dev/null); tar xzf "$T/files.tgz" -C "$APP"; OLDP=$(cat "$APP/tazmin_app/.panel" 2>/dev/null)
if [ -n "$OLDP" ] && [ "$OLDP" != "$NEWP" ] && [ -f "$APP/public_api/$NEWP/index.php" ]; then mkdir -p "$APP/public_api/$OLDP"; cp "$APP/public_api/$NEWP/index.php" "$APP/public_api/$OLDP/index.php"; rm -rf "$APP/public_api/$NEWP"; fi
DBP=$(php -r '$c=require "/var/www/tazmin/tazmin_app/config.php"; echo $c["db"]["pass"]??"";')
echo "⏳ دیتابیس…"
mysql -e "DROP DATABASE IF EXISTS tazmin; CREATE DATABASE tazmin CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
          CREATE USER IF NOT EXISTS 'tazmin'@'localhost' IDENTIFIED BY '$DBP'; ALTER USER 'tazmin'@'localhost' IDENTIFIED BY '$DBP';
          GRANT ALL ON tazmin.* TO 'tazmin'@'localhost'; FLUSH PRIVILEGES;"
mysql --default-character-set=utf8mb4 tazmin < "$T/db.sql"
chown -R www-data:www-data "$APP/tazmin_app"; chmod 600 "$APP/tazmin_app/config.php"; [ -d "$APP/tazmin_app/keys" ] && chmod 700 "$APP/tazmin_app/keys" && chmod 600 "$APP/tazmin_app/keys/"*
systemctl reload nginx 2>/dev/null || true; for s in $(systemctl list-units --type=service --all | grep -o 'php[0-9.]*-fpm' | sort -u); do systemctl restart "$s"; done
echo "✓ بازگردانی تمام شد."
echo "   مهم: یک بار بزن  sudo tazmin-update  تا آدرس پنل و دامنه‌های قبلی در وب‌سرور تنظیم شوند (رمز سورس را می‌پرسد)."
D=$(cat $APP/tazmin_app/.domain 2>/dev/null); echo "   حالا رکورد A دامنه‌ها را به IP این سرور بده و بزن:  sudo tazmin-ssl ${D:-api.tazmintaraz.ir}"
echo "   و اگر چند دامنه داری:  sudo tazmin-domains"
RS
cat > /usr/local/bin/tazmin-logs <<'LG'
#!/usr/bin/env bash
# نمایش زندهٔ خطاها (Ctrl+C برای خروج)
sudo sh -c 'tail -f /var/log/nginx/error.log /var/log/php*-fpm.log'
LG
chmod 755 /usr/local/bin/tazmin-admin-pass /usr/local/bin/tazmin-info /usr/local/bin/tazmin-check /usr/local/bin/tazmin-logs /usr/local/bin/tazmin-backup /usr/local/bin/tazmin-restore
cat > /usr/local/bin/tazmin-backup-key <<'BK'
#!/usr/bin/env bash
# ساخت کلید بازیابی پشتیبان‌های بله (فقط یک بار نشان داده می‌شود)
[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
runuser -u www-data -- php /var/www/tazmin/tazmin_app/hosts.php bk-key "${1:-}"
BK
chmod 755 /usr/local/bin/tazmin-backup-key
cat > /usr/local/bin/tazmin-restore-bale <<'RB'
#!/usr/bin/env bash
# بازگرداندن کامل همه‌چیز از پشتیبان‌های بله روی همین سرور (بعد از نصب تازه با setup.sh)
#   sudo tazmin-restore-bale        سرور اصلی + همهٔ مشتری‌ها
#   sudo tazmin-restore-bale host   بدون بله، مستقیم از هاست ذخیره
[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
A=/var/www/tazmin/tazmin_app
tz_fin(){ # بعد از هر نوع بازیابی: دسترسی‌ها، به‌روزرسانی دیتابیس، روشن کردن دوبارهٔ کارهای زمان‌دار
  local A=/var/www/tazmin/tazmin_app
  chown root:www-data "$A/config.php"; chmod 640 "$A/config.php"
  chown -R www-data:www-data "$A/storage" 2>/dev/null
  local BR; BR=$(php -r 'require "/var/www/tazmin/tazmin_app/bootstrap.php"; echo backup_root();' 2>/dev/null); [ -n "$BR" ] && chown -R www-data:www-data "$BR" 2>/dev/null
  runuser -u www-data -- php "$A/install.php" migrate >/dev/null 2>&1
  systemctl start cron 2>/dev/null; systemctl reload php*-fpm 2>/dev/null
  [ "$1" = 0 ] && { echo; echo "✅ تمام شد. حالا در ArvanCloud رکورد A دامنه‌ها را روی IP همین سرور بگذار؛"; echo "   مشتری‌ها با همان حساب و اطلاعات، بدون ورود دوباره، ادامه می‌دهند."; echo "   بعد بزن: sudo tazmin-check"; }
}
if [ "${1:-}" != site ]; then echo "⚠️ همهٔ اطلاعات فعلی این سرور با پشتیبان جایگزین می‌شود."; read -rp "ادامه؟ (yes) " OK; [ "$OK" = yes ] || exit 1; fi
if [ "${1:-}" = host ]; then # بدون بله: مستقیم از هاست ذخیره (اول فقط index.php را از 1-wordpress.zip دوباره روی همان پوشه بارگذاری کن)
  echo "قبلش: فقط index.php را از 1-wordpress.zip دوباره در همان پوشهٔ هاست ذخیره بارگذاری کن (به .cache دست نزن)."
  read -rsp "دامنهٔ هاست ذخیره (دیده نمی‌شود): " D; echo; read -rsp "نام پوشه (دیده نمی‌شود): " P; echo
  echo "کلید بازیابی روی کاغذ: فقط تکهٔ ۱ و تکهٔ ۲ (تایپ دیده نمی‌شود)."
  read -rsp "  تکهٔ ۱: " K1; echo; read -rsp "  تکهٔ ۲: " K2; echo; K="$K1|$K2"; unset K1 K2
  systemctl stop cron 2>/dev/null
  printf '\n%s|%s\n%s\n' "$D" "$P" "$K" | php "$A/restore_bale.php" hostonly; R=$?; unset D P K
  tz_fin $R; exit $R
fi
read -rsp "توکن بات مدیر (دیده نمی‌شود): " T; echo
read -rp "کد بازیابی (از آخرین پیام بات): " C
echo "کلید بازیابی روی کاغذ: فقط تکهٔ ۱ و تکهٔ ۲ لازم است، بدون شماره و پرانتز (تایپ دیده نمی‌شود)."
read -rsp "  تکهٔ ۱: " K1; echo; read -rsp "  تکهٔ ۲: " K2; echo; K="$K1|$K2"; unset K1 K2
[ "${1:-}" = site ] && { printf '%s\n%s\n%s\n' "$T" "$C" "$K" | php "$A/restore_bale.php" site; R=$?; unset T K; exit $R; }
systemctl stop cron 2>/dev/null
printf '%s\n%s\n%s\n' "$T" "$C" "$K" | php "$A/restore_bale.php"; R=$?
[ $R = 0 ] && { echo "… تازه‌ترین تغییرات از هاست ذخیره"; printf '\n\n%s\n' "$K" | php "$A/restore_bale.php" host; }
unset T K
tz_fin $R
exit $R
RB
chmod 755 /usr/local/bin/tazmin-restore-bale
cat > /usr/local/bin/tazmin-restore-files <<'RF'
#!/usr/bin/env bash
# بازگرداندن همه‌چیز از فایل‌های دانلودشده (بدون نیاز به بله یا هاست):
#   sudo tazmin-restore-files /root/پوشه
# پوشه می‌تواند بستهٔ کامل (zip یا پوشهٔ بازشده‌اش) و/یا فایل‌های .tzp دانلودشده از چت بله را داشته باشد.
[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
A=/var/www/tazmin/tazmin_app; DIR="${1:-}"
[ -n "$DIR" ] && [ -d "$DIR" ] || { echo "نام پوشه را بده: sudo tazmin-restore-files /root/پوشه"; exit 1; }
echo "⚠️ همهٔ اطلاعات فعلی این سرور با پشتیبان جایگزین می‌شود."; read -rp "ادامه؟ (yes) " OK; [ "$OK" = yes ] || exit 1
echo "کلید بازیابی روی کاغذ: فقط تکهٔ ۱ و تکهٔ ۲ (تایپ دیده نمی‌شود)."
read -rsp "  تکهٔ ۱: " K1; echo; read -rsp "  تکهٔ ۲: " K2; echo; K="$K1|$K2"; unset K1 K2
systemctl stop cron 2>/dev/null
printf '\n\n%s\n' "$K" | php "$A/restore_bale.php" files "$(readlink -f "$DIR")"; R=$?; unset K
chown root:www-data "$A/config.php"; chmod 640 "$A/config.php"; chown -R www-data:www-data "$A/storage" 2>/dev/null
BR=$(php -r 'require "/var/www/tazmin/tazmin_app/bootstrap.php"; echo backup_root();' 2>/dev/null); [ -n "$BR" ] && chown -R www-data:www-data "$BR" 2>/dev/null
runuser -u www-data -- php "$A/install.php" migrate >/dev/null 2>&1
systemctl start cron 2>/dev/null; systemctl reload php*-fpm 2>/dev/null
[ $R = 0 ] && { echo; echo "✅ تمام شد. حالا در ArvanCloud رکورد A دامنه‌ها را روی IP همین سرور بگذار."; echo "   اگر هاست ذخیره هنوز سالم است، برای تازه‌ترین تغییرات: sudo tazmin-restore-bale host"; echo "   بعد بزن: sudo tazmin-check"; }
exit $R
RF
chmod 755 /usr/local/bin/tazmin-restore-files
cat > /usr/local/bin/tazmin-backup-link <<'BL'
#!/usr/bin/env bash
# لینک مستقیم دانلود «بستهٔ کامل» (هر روز ۱۲ شب و ۱۲ ظهر ساخته می‌شود)
#   sudo tazmin-backup-link        نشان دادن لینک
#   sudo tazmin-backup-link now    همین الان یک بستهٔ تازه بساز
#   sudo tazmin-backup-link new    لینک تازه (لینک قبلی باطل می‌شود)
[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
A=/var/www/tazmin/tazmin_app
if [ "${1:-}" = now ]; then echo "… ساخت بستهٔ کامل (چند دقیقه)"; runuser -u www-data -- nice -n 10 php "$A/cron.php" pkg; fi
runuser -u www-data -- php "$A/hosts.php" bk-link "${1:-}"
BL
chmod 755 /usr/local/bin/tazmin-backup-link
cat > /usr/local/bin/tazmin-backup-test <<'BT'
#!/usr/bin/env bash
# آزمایش کامل پشتیبان‌ها بدون هیچ تغییری روی سرور:
# همهٔ پشتیبان‌های بله و هاست ذخیره دانلود، با کلید روی کاغذ رمزگشایی و شمرده می‌شوند.
[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
A=/var/www/tazmin/tazmin_app
echo "این آزمایش چیزی را عوض یا پاک نمی‌کند. (توکن و کد را خالی بگذاری، از همین سرور برداشته می‌شود)"
read -rsp "توکن بات مدیر (Enter = خودکار): " T; echo
read -rp "کد بازیابی (Enter = آخرین کد): " C
echo "کلید بازیابی روی کاغذ: فقط تکهٔ ۱ و تکهٔ ۲ لازم است، بدون شماره و پرانتز (تایپ دیده نمی‌شود)."
read -rsp "  تکهٔ ۱: " K1; echo; read -rsp "  تکهٔ ۲: " K2; echo; K="$K1|$K2"; unset K1 K2
printf '%s\n%s\n%s\n' "$T" "$C" "$K" | nice -n 10 php "$A/restore_bale.php" verify; R=$?
unset T K; exit $R
BT
chmod 755 /usr/local/bin/tazmin-backup-test
cat > /usr/local/bin/tazmin-hosts <<'HS'
#!/usr/bin/env bash
# دو هاست کمکی (cPanel) — نشانی‌ها پنهان وارد و فقط رمزشده ذخیره می‌شوند:
#   sudo tazmin-hosts backup      هاست ذخیره: پشتیبان شبانهٔ رمزشده
#   sudo tazmin-hosts monitor     هاست نگهبان: اگر سرور اصلی قطع شد در بله خبر می‌دهد
#   sudo tazmin-hosts status      وضعیت هر دو (بدون نمایش نشانی‌ها)
#   sudo tazmin-hosts monitor-bot عوض کردن بات بلهٔ هشدار نگهبان
#   sudo tazmin-hosts cron        دستور Cron Job هر دو هاست را نشان می‌دهد
#   sudo tazmin-hosts backup-now  همین الان پشتیبان بگیر و بفرست
set -uo pipefail
[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن"; exit 1; }
A=/var/www/tazmin/tazmin_app
H(){ runuser -u www-data -- php "$A/hosts.php" "$@"; }
ask(){ local v; read -rsp "$1" v; echo >&2; printf '%s' "$v"; }
setup(){ # $1=backup|monitor
  local F; F=$(H folder)
  echo; echo "════════ قدم ۱ — روی هاست $([ "$1" = backup ] && echo 'ذخیره (اولی)' || echo 'نگهبان (دومی)') ════════"
  echo "در File Manager همان هاست، داخل public_html یک پوشهٔ تازه با این نام بساز:"
  echo; echo "      $F"; echo
  echo "و فایل index.php و .htaccess داخل زیپ $([ "$1" = backup ] && echo '1-wordpress.zip' || echo '2-woocommerce.zip') را داخل همان پوشه بارگذاری کن."
  echo "(این نام را جایی ننویس؛ فقط تا آخر همین مرحله لازم است.)"
  read -rp "بعد از بارگذاری، Enter را بزن… " _
  echo "════════ قدم ۲ ════════"
  local D; D=$(ask "دامنهٔ همان هاست را بنویس (روی صفحه دیده نمی‌شود): ")
  [ -n "$D" ] || { echo "دامنه خالی است"; exit 1; }
  if [ "$1" = backup ]; then printf '%s\n%s\n' "$D" "$F" | H backup && { echo "… اولین پشتیبان در پس‌زمینه فرستاده می‌شود؛ چند دقیقهٔ دیگر بزن: sudo tazmin-hosts status"; ( runuser -u www-data -- php "$A/cron.php" offsite-now >/dev/null 2>&1 & ); }
  else local T; T=$(ask "توکن بات بلهٔ مخصوص هشدار (پیشنهادی؛ خالی = بات اصلی): "); printf '%s\n%s\n%s\n' "$D" "$F" "$T" | H monitor; fi
  unset D F T; history -c 2>/dev/null || true; }
case "${1:-}" in
backup|monitor) setup "$1";;
backup-now) echo "… پشتیبان‌گیری و ارسال (چند دقیقه)"; runuser -u www-data -- php "$A/cron.php" offsite-now >/dev/null 2>&1 && echo "✓ فرستاده شد" || echo "✗ ارسال نشد؛ بزن: sudo tazmin-hosts status";;
status) H status;;
cron) H cron;;
monitor-bot) T=$(ask "توکن بات هشدار (دیده نمی‌شود): "); printf '%s\n' "$T" | H bot-who || { unset T; exit 1; }; read -rp "این خودت هستی؟ (y/n) " OK; [ "$OK" = y ] || { echo "لغو شد. در بله بات را Start کن و دوباره بزن."; unset T; exit 1; }; read -rp "همهٔ خبرهای مدیریتی (مشتری تازه، پرداخت، پاک‌سازی، هشدارها) هم فقط با همین بات بیاید؟ (y/n) " AD; printf '%s\n%s\n' "$T" "$AD" | H monitor-bot; unset T;;
diag) F=$(ask "نام پوشه روی هاست (دیده نمی‌شود): "); D=$(ask "دامنهٔ همان هاست (دیده نمی‌شود): "); printf '%s\n%s\n' "$D" "$F" | H diag; unset D F;;
*) sed -n '2,8p' "$0" | sed 's/^# \?//';;
esac
HS
chmod 755 /usr/local/bin/tazmin-hosts
cat > /usr/local/bin/tazmin-mail <<'ML'
#!/usr/bin/env bash
# سرور ایمیل تضمین تراز روی همین سرور:
#   info@ و support@ صندوق کامل (خواندن در Gmail، Outlook یا برنامهٔ ایمیل گوشی، و ارسال از همان نشانی)
#   support@ هر ایمیل رسیده را تیکت پشتیبانی هم می‌کند؛ no-reply@ فقط برای ایمیل‌های خودکار برنامه است
#   sudo tazmin-mail              راه‌اندازی یا تکمیل (هر بار امن است)
#   sudo tazmin-mail check        بررسی DNS و سرویس‌ها
#   sudo tazmin-mail dns          نمایش دوبارهٔ رکوردهای DNS
#   sudo tazmin-mail cert         گرفتن گواهی SSL برای mail.دامنه (بعد از اضافه کردن رکورد A)
#   sudo tazmin-mail pass info    عوض کردن رمز صندوق info (یا support)
#   sudo tazmin-mail test a@b.c   ارسال ایمیل آزمایشی
set -uo pipefail
[ "$(id -u)" = 0 ] || { echo "با sudo اجرا کن: sudo tazmin-mail"; exit 1; }
APP=/var/www/tazmin; CF=/etc/tazmin-mail.conf; SEL=tazmin; USERS=/etc/dovecot/tazmin-users
g(){ echo -e "\e[32m✓\e[0m $*"; }; w(){ echo -e "\e[33m⚠\e[0m $*"; }; b(){ echo -e "\e[31m✗\e[0m $*"; }
IP=$(curl -4 -fsS --max-time 8 https://api.ipify.org 2>/dev/null || hostname -I | awk '{print $1}')
MD=""; [ -f "$CF" ] && . "$CF"
need(){ [ -n "$MD" ] || { b "اول بزن: sudo tazmin-mail"; exit 1; }; }
dkim_txt(){ tr -d '\n' < /etc/opendkim/keys/$MD/$SEL.txt | sed -E 's/.*\(\s*//; s/\s*\).*//; s/"\s*"//g; s/"//g; s/\s+/ /g'; }
show_dns(){ need
  echo; echo "════════ این رکوردها را در DNS دامنهٔ $MD اضافه کن (پنل دامنه، Cloudflare یا آروان) ════════"
  echo "۱) A      نام: mail              مقدار: $IP        (در Cloudflare/آروان: پروکسی/ابر خاموش، فقط DNS)"
  echo "۲) MX     نام: @                 مقدار: mail.$MD    اولویت: 10"
  echo "۳) TXT    نام: @   (SPF)        مقدار: v=spf1 mx ip4:$IP ~all"
  echo "         (اگر رکوردی که با v=spf1 شروع می‌شود داری، دومی نساز؛ همان را این‌طور کن)"
  echo "۴) TXT    نام: $SEL._domainkey   مقدار:"
  echo "         $(dkim_txt)"
  echo "۵) TXT    نام: _dmarc            مقدار: v=DMARC1; p=none; rua=mailto:info@$MD"
  echo; echo "۶) در پنل شرکت سرور (VPS): Reverse DNS (PTR) آی‌پی $IP  ←  mail.$MD"
  echo; echo "بعد از اضافه کردن (تا چند ساعت طول می‌کشد):  sudo tazmin-mail cert   سپس   sudo tazmin-mail check"; }
show_client(){ need
  echo; echo "════════ تنظیم در برنامهٔ ایمیل (گوشی، Outlook، Thunderbird یا Gmail) ════════"
  echo "نام کاربری: نشانی کامل (info@$MD یا support@$MD)   رمز: همان که این‌جا گذاشتی"
  echo "دریافت IMAP:  mail.$MD   پورت 993   SSL/TLS"
  echo "دریافت POP3:  mail.$MD   پورت 995   SSL/TLS   (برای «دریافت ایمیل از حساب دیگر» در Gmail)"
  echo "ارسال SMTP:   mail.$MD   پورت 587   STARTTLS   با همان نام کاربری و رمز"; }
setpass(){ local u="$1" p1 p2
  while true; do read -rsp "رمز صندوق $u@$MD (حداقل ۱۰ نویسه): " p1; echo; [ ${#p1} -ge 10 ] || { w "کوتاه است"; continue; }
    read -rsp "تکرار رمز: " p2; echo; [ "$p1" = "$p2" ] && break; w "تکرار یکی نیست"; done
  local h; h=$(doveadm pw -s SHA512-CRYPT -p "$p1"); touch "$USERS"; sed -i "/^$u@$MD:/d" "$USERS"; echo "$u@$MD:$h" >> "$USERS"
  chown root:dovecot "$USERS"; chmod 640 "$USERS"; g "رمز $u@$MD ذخیره شد"; }
mkcert(){ need
  local A; A=$(dig +short A "mail.$MD" @1.1.1.1 | tail -1)
  if [ "$A" != "$IP" ]; then w "رکورد A برای mail.$MD هنوز به $IP نمی‌رسد (${A:-ندارد})؛ فعلاً گواهی موقت. بعد از DNS بزن: sudo tazmin-mail cert"; return 1; fi
  mkdir -p /var/www/letsencrypt
  cat > /etc/nginx/conf.d/tazmin-mail.conf <<NG
server { listen 80; server_name mail.$MD; location /.well-known/acme-challenge/ { root /var/www/letsencrypt; } location / { return 404; } }
NG
  nginx -t >/dev/null 2>&1 && systemctl reload nginx
  certbot certonly --webroot -w /var/www/letsencrypt -d "mail.$MD" --non-interactive --agree-tos --register-unsafely-without-email --keep-until-expiring >/dev/null 2>&1 || { b "گرفتن گواهی برای mail.$MD نشد"; return 1; }
  mkdir -p /etc/letsencrypt/renewal-hooks/deploy; printf '#!/bin/sh\nsystemctl reload postfix dovecot 2>/dev/null || true\n' > /etc/letsencrypt/renewal-hooks/deploy/tazmin-mail.sh; chmod 755 /etc/letsencrypt/renewal-hooks/deploy/tazmin-mail.sh
  usecert "/etc/letsencrypt/live/mail.$MD/fullchain.pem" "/etc/letsencrypt/live/mail.$MD/privkey.pem"; g "گواهی SSL برای mail.$MD"; }
usecert(){ postconf -e "smtpd_tls_cert_file = $1" "smtpd_tls_key_file = $2"
  sed -i '/^ssl_cert =/d; /^ssl_key =/d' /etc/dovecot/local.conf 2>/dev/null; printf 'ssl_cert = <%s\nssl_key = <%s\n' "$1" "$2" >> /etc/dovecot/local.conf
  systemctl reload postfix dovecot 2>/dev/null || systemctl restart postfix dovecot; }
case "${1:-setup}" in
dns) show_dns; show_client; exit 0;;
cert) mkcert; exit $?;;
pass) need; [[ "${2:-}" =~ ^(info|support)$ ]] || { echo "مثال: sudo tazmin-mail pass info"; exit 1; }; setpass "$2"; exit 0;;
check) need
  for s in postfix opendkim dovecot; do systemctl is-active --quiet $s && g "$s روشن" || b "$s خاموش (journalctl -u $s)"; done
  a=$(dig +short A "mail.$MD" @1.1.1.1 | tail -1); [ "$a" = "$IP" ] && g "A: mail.$MD → $IP" || b "A برای mail.$MD: ${a:-ندارد} (باید $IP)"
  m=$(dig +short MX "$MD" @1.1.1.1 | awk '{print $2}' | sed 's/\.$//'); echo "$m" | grep -qx "mail.$MD" && g "MX درست است" || b "MX: ${m:-ندارد} (باید mail.$MD)"
  s=$(dig +short TXT "$MD" @1.1.1.1 | tr -d '"' | grep -i 'v=spf1' || true); if echo "$s" | grep -qE "$IP|(^| )mx( |$)"; then g "SPF: $s"; elif [ -n "$s" ]; then w "SPF هست ولی این سرور در آن نیست: $s"; else b "SPF پیدا نشد"; fi
  d=$(dig +short TXT "$SEL._domainkey.$MD" @1.1.1.1 | tr -d '" '); k=$(dkim_txt | grep -o 'p=[^ ;]*')
  [ -n "$d" ] && echo "$d" | grep -qF "${k:0:60}" && g "DKIM درست است" || b "DKIM پیدا نشد یا با کلید این سرور یکی نیست"
  r=$(dig +short TXT "_dmarc.$MD" @1.1.1.1 | tr -d '"'); [ -n "$r" ] && g "DMARC: $r" || w "DMARC پیدا نشد"
  p=$(dig +short -x "$IP" @1.1.1.1 | sed 's/\.$//'); [ "$p" = "mail.$MD" ] && g "PTR درست است" || w "PTR آی‌پی: ${p:-ندارد} — در پنل شرکت سرور بگذار mail.$MD"
  [ -f "/etc/letsencrypt/live/mail.$MD/fullchain.pem" ] && g "گواهی SSL معتبر mail.$MD" || w "گواهی موقت است؛ بعد از رکورد A بزن: sudo tazmin-mail cert"
  for pt in 25 587 993 995; do timeout 4 bash -c "exec 3<>/dev/tcp/127.0.0.1/$pt" 2>/dev/null && g "پورت $pt باز" || b "پورت $pt جواب نمی‌دهد"; done
  echo "صف ارسال: $(mailq | tail -1)"; exit 0;;
test) need; TO="${2:-}"; [[ "$TO" =~ ^[^@\ ]+@[^@\ ]+\.[a-z]{2,}$ ]] || { echo "مثال: sudo tazmin-mail test you@gmail.com"; exit 1; }
  printf 'Subject: =?UTF-8?B?%s?=\nFrom: no-reply@%s\nReply-To: support@%s\nTo: %s\nContent-Type: text/plain; charset=UTF-8\n\n%s\n' "$(printf 'آزمایش ایمیل تضمین تراز' | base64 -w0)" "$MD" "$MD" "$TO" "اگر این ایمیل را می‌بینی، سرور ایمیل کار می‌کند ✅" | sendmail -f "no-reply@$MD" "$TO"
  sleep 5; grep -E "to=<$TO>" /var/log/mail.log 2>/dev/null | tail -1 | grep -o 'status=.*' | head -c 300; echo
  echo "ایمیل را (پوشهٔ اسپم را هم) نگاه کن. اگر status=sent نبود، خروجی بالا را برای پشتیبانی بفرست."; exit 0;;
esac
# ================= راه‌اندازی =================
DEF=${MD:-$(sed 's/^api\.//' "$APP/tazmin_app/.domain" 2>/dev/null)}; DEF=${DEF:-tazmintaraz.ir}
read -rp "دامنهٔ ایمیل [$DEF]: " X; MD=${X:-$DEF}; MD=$(echo "$MD" | tr 'A-Z' 'a-z' | sed 's#^https\?://##; s#/.*##; s/^www\.//')
[[ "$MD" =~ ^[a-z0-9.-]+\.[a-z]{2,}$ ]] || { b "دامنه درست نیست"; exit 1; }
echo "… بررسی پورت ۲۵ خروجی"
OPEN=0; for h in gmail-smtp-in.l.google.com mx.yandex.ru mta5.am0.yahoodns.net; do timeout 8 bash -c "exec 3<>/dev/tcp/$h/25 && head -c 3 <&3" 2>/dev/null | grep -q 220 && { OPEN=1; break; }; done
if [ $OPEN = 0 ]; then b "پورت ۲۵ این سرور به بیرون بسته است؛ شرکت سرور جلوی ارسال ایمیل را گرفته."
  echo "  از پشتیبانی شرکت سرور بخواه «پورت ۲۵ خروجی (SMTP)» را باز کند، بعد دوباره بزن: sudo tazmin-mail"; exit 1; fi
g "پورت ۲۵ خروجی باز است"
export DEBIAN_FRONTEND=noninteractive
echo "postfix postfix/mailname string mail.$MD" | debconf-set-selections
echo "postfix postfix/main_mailer_type string 'Internet Site'" | debconf-set-selections
apt-get install -y -qq postfix opendkim opendkim-tools dovecot-core dovecot-imapd dovecot-pop3d dovecot-lmtpd mailutils dnsutils ssl-cert >/dev/null 2>&1 || { b "نصب بسته‌ها انجام نشد (apt)"; exit 1; }
g "Postfix، Dovecot و OpenDKIM نصب شد"
echo "MD=$MD" > "$CF"
id vmail >/dev/null 2>&1 || { groupadd -g 5000 vmail 2>/dev/null || groupadd vmail; useradd -u 5000 -g vmail -s /usr/sbin/nologin -d /var/vmail -m vmail 2>/dev/null || useradd -g vmail -s /usr/sbin/nologin -d /var/vmail -m vmail; }
VU=$(id -u vmail); VG=$(id -g vmail); mkdir -p /var/vmail; chown -R vmail:vmail /var/vmail; chmod 750 /var/vmail
# ---- رمز صندوق‌ها ----
for u in info support; do grep -q "^$u@$MD:" "$USERS" 2>/dev/null && g "صندوق $u@$MD از قبل هست (برای عوض کردن رمز: sudo tazmin-mail pass $u)" || setpass $u; done
# ---- Dovecot ----
sed -i 's/^!include auth-system.conf.ext/#!include auth-system.conf.ext/' /etc/dovecot/conf.d/10-auth.conf
cat > /etc/dovecot/local.conf <<DC
protocols = imap pop3 lmtp
listen = *
mail_location = maildir:/var/vmail/%d/%n
mail_uid = $VU
mail_gid = $VG
first_valid_uid = $VU
last_valid_uid = $VU
disable_plaintext_auth = yes
auth_mechanisms = plain login
ssl = required
ssl_min_protocol = TLSv1.2
passdb {
  driver = passwd-file
  args = scheme=SHA512-CRYPT username_format=%u $USERS
}
userdb {
  driver = static
  args = uid=$VU gid=$VG home=/var/vmail/%d/%n
}
service lmtp {
  unix_listener /var/spool/postfix/private/dovecot-lmtp {
    mode = 0600
    user = postfix
    group = postfix
  }
}
service auth {
  unix_listener /var/spool/postfix/private/auth {
    mode = 0660
    user = postfix
    group = postfix
  }
}
protocol lmtp {
  postmaster_address = postmaster@$MD
}
DC
# ---- Postfix ----
printf 'info@%s OK\nsupport@%s OK\n' "$MD" "$MD" > /etc/postfix/tz_vmailbox
printf 'no-reply@%s devnull@localhost\npostmaster@%s info@%s\nabuse@%s info@%s\nsupport@%s support@%s, ticket@tickets.tazmin\n' "$MD" "$MD" "$MD" "$MD" "$MD" "$MD" "$MD" > /etc/postfix/tz_valias
printf 'tickets.tazmin tzticket:\n' > /etc/postfix/tz_transport
printf 'info@%s info@%s\nsupport@%s support@%s\n' "$MD" "$MD" "$MD" "$MD" > /etc/postfix/tz_senders
grep -q '^devnull:' /etc/aliases || echo 'devnull: /dev/null' >> /etc/aliases
for f in tz_vmailbox tz_valias tz_transport tz_senders; do postmap /etc/postfix/$f; done; newaliases
echo "mail.$MD" > /etc/mailname
postconf -e "myhostname = mail.$MD" "mydomain = $MD" "myorigin = $MD" "inet_interfaces = all" "inet_protocols = ipv4" "mydestination = localhost" \
  "virtual_mailbox_domains = $MD" "virtual_mailbox_maps = hash:/etc/postfix/tz_vmailbox" "virtual_alias_maps = hash:/etc/postfix/tz_valias" \
  "virtual_transport = lmtp:unix:private/dovecot-lmtp" "transport_maps = hash:/etc/postfix/tz_transport" "tzticket_destination_recipient_limit = 1" \
  "smtpd_tls_security_level = may" "smtp_tls_security_level = may" "smtpd_tls_mandatory_protocols = !SSLv2,!SSLv3,!TLSv1,!TLSv1.1" "smtpd_tls_protocols = !SSLv2,!SSLv3,!TLSv1,!TLSv1.1" \
  "smtpd_sasl_type = dovecot" "smtpd_sasl_path = private/auth" "smtpd_sasl_auth_enable = no" "smtpd_sender_login_maps = hash:/etc/postfix/tz_senders" \
  "mynetworks = 127.0.0.0/8" "smtpd_helo_required = yes" "disable_vrfy_command = yes" "message_size_limit = 26214400" "smtp_helo_name = mail.$MD" \
  "smtpd_relay_restrictions = permit_mynetworks, permit_sasl_authenticated, reject_unauth_destination" \
  "smtpd_recipient_restrictions = permit_mynetworks, permit_sasl_authenticated, reject_unauth_destination, reject_non_fqdn_recipient, reject_unknown_recipient_domain" \
  "smtpd_sender_restrictions = permit_mynetworks, permit_sasl_authenticated, reject_non_fqdn_sender, reject_unknown_sender_domain" \
  "milter_default_action = accept" "milter_protocol = 6" "smtpd_milters = inet:127.0.0.1:8891" "non_smtpd_milters = inet:127.0.0.1:8891"
postconf -M submission/inet="submission inet n - y - - smtpd"
postconf -P "submission/inet/syslog_name=postfix/submission" "submission/inet/smtpd_tls_security_level=encrypt" "submission/inet/smtpd_sasl_auth_enable=yes" \
  "submission/inet/smtpd_client_restrictions=permit_sasl_authenticated,reject" "submission/inet/smtpd_sender_restrictions=reject_sender_login_mismatch,permit_sasl_authenticated,reject" \
  "submission/inet/smtpd_recipient_restrictions=permit_sasl_authenticated,reject" "submission/inet/smtpd_relay_restrictions=permit_sasl_authenticated,reject"
postconf -M tzticket/unix="tzticket unix - n n - 2 pipe flags=Rq user=www-data argv=/usr/bin/php $APP/tazmin_app/mail_in.php"
# ---- DKIM ----
mkdir -p /etc/opendkim/keys/$MD
[ -f /etc/opendkim/keys/$MD/$SEL.private ] || opendkim-genkey -b 2048 -d "$MD" -D /etc/opendkim/keys/$MD -s $SEL
chown -R opendkim:opendkim /etc/opendkim; chmod 700 /etc/opendkim/keys/$MD
cat > /etc/opendkim.conf <<OD
Syslog yes
UMask 007
Mode sv
Canonicalization relaxed/simple
OversignHeaders From
KeyTable /etc/opendkim/KeyTable
SigningTable refile:/etc/opendkim/SigningTable
InternalHosts /etc/opendkim/TrustedHosts
Socket inet:8891@127.0.0.1
PidFile /run/opendkim/opendkim.pid
UserID opendkim
OD
echo "$SEL._domainkey.$MD $MD:$SEL:/etc/opendkim/keys/$MD/$SEL.private" > /etc/opendkim/KeyTable
echo "*@$MD $SEL._domainkey.$MD" > /etc/opendkim/SigningTable
printf '127.0.0.1\nlocalhost\n' > /etc/opendkim/TrustedHosts
if [ -f /etc/default/opendkim ]; then sed -i '/^SOCKET=/d' /etc/default/opendkim; echo 'SOCKET=inet:8891@127.0.0.1' >> /etc/default/opendkim; fi
[ -x /lib/opendkim/opendkim.service.generate ] && /lib/opendkim/opendkim.service.generate >/dev/null 2>&1 && systemctl daemon-reload
# ---- گواهی (اگر DNS آماده است گواهی واقعی، وگرنه موقت) ----
mkcert || usecert /etc/ssl/certs/ssl-cert-snakeoil.pem /etc/ssl/private/ssl-cert-snakeoil.key
systemctl enable opendkim dovecot postfix >/dev/null 2>&1; systemctl restart opendkim dovecot postfix
ok=1; for s in postfix opendkim dovecot; do systemctl is-active --quiet $s || { b "$s روشن نشد: journalctl -u $s -n 30"; ok=0; }; done
[ $ok = 1 ] && g "سرور ایمیل روشن است"
# ---- دیوار آتش و fail2ban ----
for pt in 25 587 993 995; do ufw allow $pt/tcp >/dev/null 2>&1; done; g "پورت‌های ۲۵، ۵۸۷، ۹۹۳ و ۹۹۵ باز شد"
cat > /etc/fail2ban/jail.d/tazmin-mail.conf <<F2
[postfix-sasl]
enabled = true
[dovecot]
enabled = true
F2
systemctl restart fail2ban >/dev/null 2>&1 && g "fail2ban جلوی حدس رمز صندوق‌ها را می‌گیرد"
# ---- برنامه: ایمیل‌های خودکار از no-reply@، پاسخ‌ها به support@ ----
sudo -u www-data php -r 'require "/var/www/tazmin/tazmin_app/bootstrap.php"; $d=$argv[1]; $c = mail_cfg(); $c = array_merge($c, ["on"=>1,"host"=>"127.0.0.1","port"=>25,"sec"=>"none","user"=>"","pass"=>"","from"=>"no-reply@$d","reply"=>"support@$d","support"=>"support@$d","info"=>"info@$d","name"=>$c["name"] ?: "تضمین تراز"]); setting_set("mail_cfg", json_encode($c, JSON_UNESCAPED_UNICODE)); echo "ok";' "$MD" >/dev/null && g "پنل ← ایمیل تنظیم شد: no-reply@$MD (خودکار)، support@$MD (پشتیبانی و تیکت)، info@$MD"
show_dns; show_client
ML
chmod 755 /usr/local/bin/tazmin-mail
cat > /usr/local/bin/tazmin-deploy-key <<'DK'
#!/usr/bin/env bash
# کلید «مسیر دوم به‌روزرسانی»: GitHub Actions فایل‌ها را مستقیم به همین سرور می‌فرستد (وقتی سرور به گیت‌هاب نمی‌رسد)
K=$(sudo runuser -u www-data -- php -r 'require "/var/www/tazmin/tazmin_app/bootstrap.php"; $k=bin2hex(random_bytes(32)); setting_set("deploy_key",$k); echo $k;')
[ ${#K} -eq 64 ] || { echo "ساخت کلید نشد"; exit 1; }
echo
echo "کلید ساخته شد. حالا در گیت‌هاب:"
echo "  مخزن Factor-Saz ← Settings ← Secrets and variables ← Actions ← New repository secret"
echo "  Name:   DEPLOY_KEY"
echo "  Secret: (خط زیر را کامل کپی کن)"
echo
echo "$K"
echo
echo "این کلید را در چت یا جای دیگری نفرست؛ فقط در گیت‌هاب بگذار. با اجرای دوبارهٔ همین دستور، کلید قبلی باطل می‌شود."
DK
chmod 755 /usr/local/bin/tazmin-deploy-key
cat > /usr/local/bin/tazmin-security <<'SEC'
#!/usr/bin/env bash
# بررسی امنیت سرور تضمین تراز و (با اجازه) سخت‌تر کردن آن
G='\033[1;32m✓\033[0m'; R='\033[1;31m✗\033[0m'; Y='\033[1;33m!\033[0m'
echo "======== امنیت سرور ========"
ufw status | grep -q "Status: active" && echo -e "$G دیوار آتش (ufw) روشن" || echo -e "$R دیوار آتش خاموش  ←  sudo ufw allow OpenSSH; sudo ufw allow 'Nginx Full'; sudo ufw enable"
systemctl is-active --quiet fail2ban && echo -e "$G fail2ban روشن (جلوی حدس رمز SSH)" || echo -e "$R fail2ban خاموش  ←  sudo systemctl enable --now fail2ban"
[ -f /etc/apt/apt.conf.d/20auto-upgrades ] && grep -q '"1"' /etc/apt/apt.conf.d/20auto-upgrades && echo -e "$G به‌روزرسانی امنیتی خودکار روشن" || echo -e "$Y به‌روزرسانی خودکار  ←  sudo dpkg-reconfigure unattended-upgrades"
PA=$(sshd -T 2>/dev/null | awk '/^passwordauthentication/{print $2}'); RL=$(sshd -T 2>/dev/null | awk '/^permitrootlogin/{print $2}')
[ "$PA" = "no" ] && echo -e "$G ورود SSH فقط با کلید" || echo -e "$Y ورود SSH با رمز هم ممکن است (بهتر: فقط کلید)"
[ "$RL" = "no" ] || [ "$RL" = "prohibit-password" ] || [ "$RL" = "without-password" ] && echo -e "$G ورود root با رمز بسته" || echo -e "$Y ورود root با رمز باز است"
C=/var/www/tazmin/tazmin_app/config.php; [ "$(stat -c %a $C 2>/dev/null)" = "600" ] && echo -e "$G دسترسی config.php درست (600)" || echo -e "$R دسترسی config.php  ←  sudo chmod 600 $C"
grep -q "'debug' => true" $C 2>/dev/null && echo -e "$R حالت debug روشن است!" || echo -e "$G حالت debug خاموش"
for d in $(cat /var/www/tazmin/tazmin_app/.domain /var/www/tazmin/tazmin_app/.domains 2>/dev/null); do E=$(echo | timeout 6 openssl s_client -servername $d -connect $d:443 2>/dev/null | openssl x509 -noout -enddate 2>/dev/null | cut -d= -f2)
  [ -n "$E" ] && echo -e "$G SSL $d تا $E" || echo -e "$Y SSL $d بررسی نشد"; done
echo "پورت‌های باز:"; ss -tlnp 2>/dev/null | awk 'NR>1{print "   "$4}' | sort -u
echo "آخرین ورودهای SSH:"; last -n 5 -a 2>/dev/null | head -5 | sed 's/^/   /'
echo "IPهای مسدودشده توسط fail2ban:"; fail2ban-client status sshd 2>/dev/null | grep -E "Currently banned|Total banned" | sed 's/^/   /'
echo
if [ "$1" = "--harden" ]; then
  echo "======== سخت‌تر کردن ========"
  ufw allow OpenSSH >/dev/null; ufw allow 'Nginx Full' >/dev/null; ufw --force enable >/dev/null && echo -e "$G ufw"
  systemctl enable --now fail2ban >/dev/null 2>&1 && echo -e "$G fail2ban"
  chmod 600 $C; chmod 700 /var/www/tazmin/tazmin_app/keys 2>/dev/null; echo -e "$G دسترسی فایل‌ها"
  U=${SUDO_USER:-root}; H=$(getent passwd "$U" | cut -d: -f6)
  if [ -s "$H/.ssh/authorized_keys" ] || [ -s /root/.ssh/authorized_keys ]; then
    read -rp "کلید SSH پیدا شد. ورود SSH با رمز بسته شود (فقط با کلید)؟ مطمئن باش با کلید وارد می‌شوی. [y/N] " A < /dev/tty
    if [ "$A" = "y" ]; then printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin prohibit-password\n' > /etc/ssh/sshd_config.d/99-tazmin.conf; sshd -t && systemctl reload ssh 2>/dev/null || systemctl reload sshd; echo -e "$G فقط ورود با کلید"; fi
  else echo -e "$Y کلید SSH روی سرور نیست؛ ورود با رمز بسته نشد (وگرنه خودت هم بیرون می‌مانی). راهنما: پوشهٔ 03-سرور ← امنیت"; fi
fi
[ "$1" = "--harden" ] || echo "برای اعمال اصلاحات امن:  sudo tazmin-security --harden"
SEC
chmod 755 /usr/local/bin/tazmin-security
chmod 755 /usr/local/bin/tazmin-github-token /usr/local/bin/tazmin-apk
chmod 755 /usr/local/bin/tazmin-update
say "۸/۸ گواهی SSL"
if [ -n "${DOMAIN:-}" ] && [ -d "/etc/letsencrypt/live/$DOMAIN" ]; then
  ok "SSL از قبل فعال است"
elif [ -n "${DOMAIN:-}" ] && [ "$(dig +short A "$DOMAIN" | tail -1)" = "$IP" ]; then
  if [ -n "${EMAIL:-}" ]; then certbot --nginx -d "$DOMAIN" --non-interactive --agree-tos -m "$EMAIL" --redirect >/dev/null && ok "SSL فعال شد"
  else tazmin-ssl "$DOMAIN"; fi
else
  warn "دامنه هنوز به این سرور وصل نیست. بعد از ساختن رکورد A بزن:  sudo tazmin-ssl ${DOMAIN:-api.tazmintaraz.ir}"
fi

echo; echo "================ بررسی نهایی ================"
runuser -u www-data -- php "$APP/tazmin_app/install.php" check || true
echo
if [ -n "${DOMAIN:-}" ] && [ -d "/etc/letsencrypt/live/$DOMAIN" ]; then P=$(curl -fsS --max-time 8 --resolve "$DOMAIN:443:127.0.0.1" "https://$DOMAIN/v1/ping" || echo "جواب نداد"); else P=$(curl -fsS --max-time 5 "http://127.0.0.1/v1/ping" -H "Host: ${DOMAIN:-localhost}" || echo "جواب نداد"); fi
echo "آزمایش API: $P"
echo "=============================================="
ok "نصب تمام شد"
echo "آدرس API:          https://${DOMAIN:-دامنه}/v1/ping"
if [ "$UPDATE" = 0 ]; then echo "پنل مدیریت (مخفی): https://${DOMAIN:-دامنه}/$PANEL/"; echo "این آدرس پنل را جایی امن یادداشت کن و در چت نفرست."; else echo "آدرس پنل مدیریت عوض نشده (برای دیدنش: cat $APP/tazmin_app/.panel)"; fi
[ -f "$APP/tazmin_app/storage/hosts.enc" ] || echo "مورد «پشتیبان هاست دوم» تا وقتی «sudo tazmin-hosts backup» را نزده‌ای ✗ می‌ماند."
