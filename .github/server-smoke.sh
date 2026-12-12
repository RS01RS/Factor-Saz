#!/usr/bin/env bash
# تست خودکار کد سرور پیش از انتشار: خطای نحوی PHP + نصب روی SQLite + چند درخواست اصلی
set -euo pipefail
S="$1"; A="$S/app"; P=8090; Q=8091
echo "== php lint"; bad=0
while IFS= read -r -d '' f; do php -l "$f" >/dev/null 2>/tmp/lint.err || { cat /tmp/lint.err; bad=1; }; done < <(find "$S" -name '*.php' -print0)
[ $bad = 0 ] || { echo "::error::PHP syntax error"; exit 1; }
mkdir -p "$A/storage"
cat > "$A/config.php" <<PHP
<?php
return ['db'=>['dsn'=>'${DB_DSN:-sqlite:$A/storage/ci.db}','user'=>'${DB_USER:-}','pass'=>'${DB_PASS:-}'],
'secret'=>'$(openssl rand -hex 32)','master_key'=>'$(openssl rand -hex 32)',
'sms'=>['provider'=>'log','api_key'=>'x','template'=>'t'],
'limits'=>['phone_gap_sec'=>1,'phone_per_hour'=>99,'phone_per_day'=>99,'ip_per_hour'=>999,'ip_per_day'=>999,'global_per_day'=>9999,'verify_attempts'=>5,'ip_verify_hour'=>999],
'otp_ttl_sec'=>120,'token_days'=>180,'ip_header'=>'',
'backup'=>['dir'=>'$A/storage/backups','max_mb'=>25,'keep'=>['manual'=>5,'d'=>7,'w'=>5,'m'=>6]],
'admin'=>['user'=>'admin','pass_hash'=>password_hash('x',PASSWORD_DEFAULT),'phone'=>'09120000000','allow_ips'=>[]],
'offsite'=>['url'=>'','token'=>'','key'=>'','local_dir'=>'$A/storage/sb','keep_local'=>7],'enforce_plans'=>false,'plans'=>[],'debug'=>true];
PHP
[ -e "$S/tazmin_app" ] || ln -s "$A" "$S/tazmin_app"
echo "== migrate"; php "$A/install.php" migrate
echo "== cron"; php "$A/cron.php" health >/dev/null
php -S 127.0.0.1:$P -t "$S/public_api" "$S/public_api/index.php" >/tmp/php-api.log 2>&1 & PA=$!
(cd "$S/public_api/admin" && php -S 127.0.0.1:$Q >/tmp/php-adm.log 2>&1) & PB=$!
trap 'kill $PA $PB 2>/dev/null || true' EXIT
sleep 2
H=(-H 'X-TT-Client: web/L2' -H 'Accept: application/json')
chk() { # $1=name $2=url $3=expect-code $4=grep
  local o c; o=$(curl -s -o /tmp/body -w '%{http_code}' "${@:5}" "$2") || true; c=$o
  if [ "$c" != "$3" ] || ! grep -q -- "$4" /tmp/body; then echo "::error::$1 → $c"; head -c 400 /tmp/body; echo; tail -20 /tmp/php-api.log; exit 1; fi
  echo "ok  $1 ($c)"
}
chk ping       "http://127.0.0.1:$P/v1/ping"            200 '"ok"' "${H[@]}"
chk health     "http://127.0.0.1:$P/v1/health"          200 '"ok"' "${H[@]}"
chk latest     "http://127.0.0.1:$P/v1/app/latest?d=00" 404 'none' "${H[@]}"
chk manifest   "http://127.0.0.1:$P/v1/app/ui-manifest" 404 'no web' "${H[@]}"
chk appcfg     "http://127.0.0.1:$P/v1/appcfg"          200 '{'    "${H[@]}"
rm -f "$(php -r 'echo sys_get_temp_dir();')/tazmin-sms.log"
chk otp-send   "http://127.0.0.1:$P/v1/otp/send"        200 '"ok"' "${H[@]}" -X POST -H 'Content-Type: application/json' -d '{"phone":"09123334444"}'
CODE=$(awk '/^09123334444 [0-9]+$/{c=$2} END{print c}' "$(php -r 'echo sys_get_temp_dir();')/tazmin-sms.log")
[ -n "$CODE" ] || { echo "::error::no otp code"; exit 1; }
chk otp-verify "http://127.0.0.1:$P/v1/otp/verify"      200 'token' "${H[@]}" -X POST -H 'Content-Type: application/json' -d '{"phone":"09123334444","code":"'"$CODE"'"}'
TOK=$(php -r '$j=json_decode(file_get_contents("/tmp/body"),true);echo $j["token"]??"";')
chk me         "http://127.0.0.1:$P/v1/me"              200 '09123334444' "${H[@]}" -H "Authorization: Bearer $TOK"
chk admin      "http://127.0.0.1:$Q/"                   200 'ورود مدیر'
# پنل بعد از ورود (نشست ساختگی؛ همان مسیری که با کوکی اجرا می‌شود)
SK=$(php -r 'echo bin2hex(random_bytes(32));'); CS=$(php -r 'echo bin2hex(random_bytes(32));')
php -r 'require "'"$A"'/bootstrap.php"; App::q("INSERT INTO admin_sess (sh, created, last, ip, stage, csrf) VALUES (?,?,?,?,2,?)", [App::hmac("adm|".$argv[1]), time(), time(), "127.0.0.1", $argv[2]]);' "$SK" "$CS"
for pg in dash users orders coupons sms tickets ops appcfg news errors ai psp site guard admdev audit plans mail mailcamp wipes; do
  chk "admin:$pg" "http://127.0.0.1:$Q/?p=$pg" 200 '</html>' -H "Cookie: __Host-tzadm=$SK"
done
# پلن‌ها و امکانات: پلن «پرو» همگام‌سازی بگیرد و نامش عوض شود؛ برنامه باید همین را ببیند
php -r 'require "'"$A"'/bootstrap.php"; setting_set("enforce_plans","1"); App::q("UPDATE users SET plan=?, plan_until=? WHERE phone=?", ["pro", time()+86400, "09123334444"]);'
curl -s -o /dev/null -X POST "http://127.0.0.1:$Q/?p=plans" -H "Cookie: __Host-tzadm=$SK" --data-urlencode "csrf=$CS" --data-urlencode "a=save" --data-urlencode "names[pro]=پروی تست" \
  --data-urlencode "f[pro][multi_device]=1" --data-urlencode "f[pro][orders]=1" --data-urlencode "feats[orders]=سفارش تست" --data-urlencode "notes[pro]=پشتیبانی تلفنی"
chk plans-me   "http://127.0.0.1:$P/v1/me"              200 'پروی تست' "${H[@]}" -H "Authorization: Bearer $TOK"
grep -q 'multi_device' /tmp/body && grep -q 'سفارش تست' /tmp/body && grep -q 'پشتیبانی تلفنی' /tmp/body || { echo "::error::plan editor not applied"; head -c 600 /tmp/body; exit 1; }
chk admin:plans2 "http://127.0.0.1:$Q/?p=plans" 200 'پروی تست' -H "Cookie: __Host-tzadm=$SK"
# سایت: ناحیهٔ کاربری، دانلود فقط بعد از ثبت‌نام، ایمیل، احراز هویت، کارت
HS=(-H 'Host: tazmintaraz.ir')
chk site-account "http://127.0.0.1:$P/account" 200 'ناحیهٔ کاربری' "${HS[@]}"
chk site-dl-lock "http://127.0.0.1:$P/downloads" 200 'اول ثبت‌نام کن' "${HS[@]}"
c=$(curl -s -o /dev/null -w '%{http_code}' "${HS[@]}" "http://127.0.0.1:$P/get/android"); [ "$c" = 302 ] || { echo "::error::/get/android without signup → $c"; exit 1; }
chk me-email   "http://127.0.0.1:$P/v1/me" 200 'ali@example.com' "${H[@]}" -H "Authorization: Bearer $TOK" -X POST -H 'Content-Type: application/json' -d '{"first_name":"علی","last_name":"تست","biz_type":"فروشگاه","email":"ali@example.com"}'
chk kyc        "http://127.0.0.1:$P/v1/profile/kyc" 200 'pending' "${H[@]}" -H "Authorization: Bearer $TOK" -X POST -H 'Content-Type: application/json' -d '{"nc":"0013542419","birth":"1370/05/20"}'
chk cards      "http://127.0.0.1:$P/v1/profile/cards" 200 '6037' "${H[@]}" -H "Authorization: Bearer $TOK" -X POST -H 'Content-Type: application/json' -d '{"card":"6037991234567893","owner":"علی"}'
chk logins     "http://127.0.0.1:$P/v1/profile/logins" 200 'list' "${H[@]}" -H "Authorization: Bearer $TOK"
c=$(curl -s -o /dev/null -w '%{http_code}' "${HS[@]}" -H "Cookie: __Host-tzs=$TOK" "http://127.0.0.1:$P/get/android"); [ "$c" != 302 ] || { echo "::error::/get/android after signup still locked"; exit 1; }
php -r 'require "'"$A"'/bootstrap.php"; setting_set("mail_cfg", json_encode(["on"=>1,"host"=>"127.0.0.1","port"=>1,"sec"=>"none","from"=>"no-reply@example.com","info"=>"info@example.com"]));'
chk otp-email  "http://127.0.0.1:$P/v1/otp/send-email" 200 'sent' "${H[@]}" -X POST -H 'Content-Type: application/json' -d '{"phone":"09123334444"}'
curl -s -o /dev/null -X POST "http://127.0.0.1:$Q/?p=mailcamp" -H "Cookie: __Host-tzadm=$SK" --data-urlencode "csrf=$CS" --data-urlencode "a=send" --data-urlencode "sure=1" --data-urlencode "subj=تخفیف" --data-urlencode "text=سلام {first}" --data-urlencode "code=OFF30"
n=$(php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT COUNT(*) c FROM mail_q WHERE camp_id>0")["c"];'); [ "$n" -ge 1 ] || { echo "::error::mail campaign did not queue ($n)"; exit 1; }
VL=$(php -r 'require "'"$A"'/bootstrap.php"; $u=App::one("SELECT * FROM users WHERE phone=?",["09123334444"]); echo parse_url(email_verify_link($u,$u["email"]), PHP_URL_PATH);')
chk verify-email "http://127.0.0.1:$P$VL" 200 'تأیید می‌کنم' "${HS[@]}"
chk verify-email2 "http://127.0.0.1:$P$VL" 200 'تأیید شد' "${HS[@]}" -X POST
chk me-email2  "http://127.0.0.1:$P/v1/me" 200 'ali2@example.com' "${H[@]}" -H "Authorization: Bearer $TOK" -X POST -H 'Content-Type: application/json' -d '{"first_name":"علی","last_name":"تست","biz_type":"فروشگاه","email":"ali2@example.com"}'
n=$(php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT COUNT(*) c FROM mail_q WHERE kind=\"verify\"")["c"];'); [ "$n" -ge 1 ] || { echo "::error::email verification not sent automatically"; exit 1; }
UIDN=$(php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT id FROM users WHERE phone=?",["09123334444"])["id"];')
curl -s -o /dev/null -X POST "http://127.0.0.1:$Q/?p=act" -H "Cookie: __Host-tzadm=$SK" --data-urlencode "csrf=$CS" -d "a=plan&uid=$UIDN&plan=adv&days=365&mode=set"
curl -s -o /dev/null -X POST "http://127.0.0.1:$Q/?p=act" -H "Cookie: __Host-tzadm=$SK" --data-urlencode "csrf=$CS" -d "a=plan&uid=$UIDN&plan=basic&days=30&mode=set"
curl -s -o /dev/null -X POST "http://127.0.0.1:$Q/?p=act" -H "Cookie: __Host-tzadm=$SK" --data-urlencode "csrf=$CS" -d "a=ent_over&uid=$UIDN&plan_only=on&f%5Bweb%5D=on&f%5Bfonts%5D=off&lim%5Bdevices%5D=4"
php -r 'require "'"$A"'/bootstrap.php"; $u=App::one("SELECT * FROM users WHERE phone=?",["09123334444"]); $e=entitlements($u);
 if ($e["plan"]!=="basic" || !$e["enforce"] || !in_array("web",$e["features"],true) || in_array("fonts",$e["features"],true) || $e["limits"]["devices"]!==4) { echo "::error::admin downgrade/override failed ".json_encode([$e["plan"],$e["enforce"],$e["limits"]]); exit(1); } echo "✓ plan downgrade + per-customer features
";' || exit 1
chk admin:user-ent "http://127.0.0.1:$Q/?p=user&id=$UIDN" 200 'کنترل امکانات' -H "Cookie: __Host-tzadm=$SK"
chk admin:mailcamp2 "http://127.0.0.1:$Q/?p=mailcamp" 200 'تخفیف' -H "Cookie: __Host-tzadm=$SK"
# پاک کردن کامل اطلاعات با کد پیامکی + ثبت برای مدیر
chk wipe-bad   "http://127.0.0.1:$P/v1/wipe/do" 400 'code' "${H[@]}" -H "Authorization: Bearer $TOK" -X POST -H 'Content-Type: application/json' -d '{"confirm":"پاک کن","code":"000000","scope":{"cloud":true}}'
chk wipe-send  "http://127.0.0.1:$P/v1/verify/send" 200 'ttl' "${H[@]}" -H "Authorization: Bearer $TOK" -X POST -H 'Content-Type: application/json' -d '{"purpose":"wipe"}'
WC=$(awk '/^09123334444 [0-9]+$/{c=$2} END{print c}' "$(php -r 'echo sys_get_temp_dir();')/tazmin-sms.log")
chk wipe-do    "http://127.0.0.1:$P/v1/wipe/do" 200 'counts' "${H[@]}" -H "Authorization: Bearer $TOK" -X POST -H 'Content-Type: application/json' -d '{"confirm":"پاک کن","code":"'"$WC"'","scope":{"device":true,"cloud":true,"backups":true,"sms":true},"dev":{"name":"اندروید تست","pf":"and","ver":"9.9","counts":{"فاکتور":3}}}'
chk admin:wipes "http://127.0.0.1:$Q/?p=wipes" 200 '09123334444' -H "Cookie: __Host-tzadm=$SK"
php -r 'require "'"$A"'/bootstrap.php"; $w=App::one("SELECT * FROM wipe_log ORDER BY id DESC"); $c=json_decode($w["counts"],true); $f=hold_dir()."/".($c["hold"]??"");
 if (!is_file($f)) { echo "::error::hold file missing\n"; exit(1); } if (!in_array(($c["hold"]??""), array_column(hold_list("hold_q"),"name"), true)) { echo "::error::hold not queued\n"; exit(1); }
 if (hold_restore($c["hold"]) < 0) { echo "::error::hold restore failed\n"; exit(1); } echo "✓ hidden hold + restore\n";' || exit 1
grep -q 'سرور دوم' /tmp/body && { echo "::error::second server mentioned to customer"; exit 1; } || true
# هاست‌های کمکی: جفت شدن، ارسال، نگهبان؛ هیچ نشانی ساده‌ای ذخیره نشود
HT=$(mktemp -d); for h in 1 2; do mkdir -p $HT/h$h/public_html/abcdefgh1234$h; done
cp "$S/hosts/r/index.php" $HT/h1/public_html/abcdefgh12341/; cp "$S/hosts/m/index.php" $HT/h2/public_html/abcdefgh12342/
php -S 127.0.0.1:8095 -t $HT/h1/public_html >/dev/null 2>&1 & R1=$!; php -S 127.0.0.1:8096 -t $HT/h2/public_html >/dev/null 2>&1 & R2=$!; sleep 1
printf 'http://127.0.0.1:8095\nabcdefgh12341\n' | TZ_HOSTS_TEST=1 php "$A/hosts.php" backup >/dev/null || { echo "::error::backup host pair"; exit 1; }
printf 'http://127.0.0.1:8096\nabcdefgh12342\n\n' | TZ_HOSTS_TEST=1 php "$A/hosts.php" monitor >/dev/null || { echo "::error::monitor host pair"; exit 1; }
php "$A/cron.php" offsite-now >/dev/null || { echo "::error::offsite send"; exit 1; }
php "$A/hosts.php" status > /tmp/hst.txt; grep -q 'نسخهٔ کامل سرور: [1-9]' /tmp/hst.txt || { echo "::error::host status"; cat /tmp/hst.txt; exit 1; }
[ "$(curl -s -o /dev/null -w '%{http_code}' 'http://127.0.0.1:8095/abcdefgh12341/?a=ping')" = 404 ] || { echo "::error::receiver not hidden"; exit 1; }
grep -rqs '127.0.0.1:809' "$A/storage" $HT/h1/.cache $HT/h2/.cache && { echo "::error::host address stored in plain text"; exit 1; }
kill $R1 $R2 2>/dev/null; echo "✓ hidden helper hosts"
# بات مدیر: گزارش‌ها ساخته شوند و غریبه‌ها هیچ جوابی نگیرند
php -r 'require "'"$A"'/bootstrap.php"; setting_set("bale_admin_chat","777"); setting_set("bale_admin_token", seal("123456:ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
 foreach (["abot_server","abot_users","abot_sales","abot_tickets","abot_hosts","abot_wipes","abot_security"] as $f) { $x=$f(); if (!is_string($x) || mb_strlen($x)<10) { echo "::error::$f\n"; exit(1);} }
 if (!str_contains(abot_user("0912"), "0") && !str_contains(abot_user("0912"), "پیدا")) { echo "::error::abot_user\n"; exit(1); }
 $t0=microtime(true); abot_handle(["message"=>["chat"=>["id"=>999,"type"=>"private"],"text"=>"📊 وضعیت سرور"]]); if (microtime(true)-$t0>1) { echo "::error::stranger got processed\n"; exit(1); }
 echo "✓ admin bot reports + strangers ignored\n";' || exit 1
chk abot-wrong "http://127.0.0.1:$P/v1/bot/adm/wrongsecret" 200 'ok' "${H[@]}" -X POST -H 'Content-Type: application/json' -d '{"message":{"chat":{"id":777},"text":"x"}}'
# پشتیبان رمزشده در بله + بازیابی کامل (با بلهٔ ساختگی)
MB=$(dirname "$0")/mock/bale.php; rm -rf "$(php -r 'echo sys_get_temp_dir();')/mockbale"
php -S 127.0.0.1:8099 "$MB" >/dev/null 2>&1 & RM=$!; sleep 1; export TZ_BALE_API=http://127.0.0.1:8099
KEY=$(php "$A/hosts.php" bk-key | grep -o ')  [A-Za-z0-9+/=]*' | sed 's/)  //' | tr -d '\n')
php -r 'require "'"$A"'/bootstrap.php"; setting_set("bale_admin_chat","777"); setting_set("bale_admin_token", seal("123456:ABCDEFGHIJKLMNOPQRSTUVWXYZ")); App::q("INSERT INTO ws_docs (ws_id,col,rid,data,rev,by_user,deleted,updated) VALUES (9,\"inv\",\"bk1\",\"D1\",1,1,0,?)",[time()]);'
php "$A/cron.php" balebk | grep -q '"kind":"M"' || { echo "::error::bale backup M"; exit 1; }
php -r 'require "'"$A"'/bootstrap.php"; App::q("INSERT INTO ws_docs (ws_id,col,rid,data,rev,by_user,deleted,updated) VALUES (9,\"inv\",\"bk2\",\"D2\",2,1,0,?)",[time()+5]);'; sleep 1
php "$A/cron.php" balebk H | grep -q '"kind":"H"' || { echo "::error::bale backup H"; exit 1; }
CODE=$(php -r 'require "'"$A"'/bootstrap.php"; require_once "'"$A"'/lib/balebk.php"; echo bk_state()["code"];')
php -r 'require "'"$A"'/bootstrap.php"; App::q("DELETE FROM ws_docs WHERE ws_id=9");'
printf '%s\n%s\n%s\n' "123456:ABCDEFGHIJKLMNOPQRSTUVWXYZ" "$CODE" "$KEY" | php "$A/restore_bale.php" >/dev/null || { echo "::error::bale restore"; exit 1; }
[ "$(php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT COUNT(*) c FROM ws_docs WHERE ws_id=9")["c"];')" = 2 ] || { echo "::error::bale restore incomplete"; exit 1; }
printf '%s\n%s\n%s\n' "123456:ABCDEFGHIJKLMNOPQRSTUVWXYZ" "$CODE" "AAAA$KEY" | php "$A/restore_bale.php" >/dev/null 2>&1 && { echo "::error::wrong key accepted"; exit 1; }
kill $RM 2>/dev/null; unset TZ_BALE_API; echo "✓ bale backup + full restore"
# هر ۵ دقیقه به هاست ذخیره + بازیابی تازه‌ترین تغییرات از آن‌جا
cp "$S/hosts/r/index.php" $HT/h1/public_html/abcdefgh12341/index.php
php -S 127.0.0.1:8095 -t $HT/h1/public_html >/dev/null 2>&1 & R1=$!; sleep 1
php "$A/cron.php" hostsync | grep -q '"kind":"full"' || { echo "::error::hostsync full"; exit 1; }
php -r 'require "'"$A"'/bootstrap.php"; App::q("INSERT INTO ws_docs (ws_id,col,rid,data,rev,by_user,deleted,updated) VALUES (9,\"inv\",\"bk3\",\"D3\",3,1,0,?)",[time()+5]);'; sleep 2
php "$A/cron.php" hostsync | grep -q '"kind":"inc"' || { echo "::error::hostsync inc"; exit 1; }
php -r 'require "'"$A"'/bootstrap.php"; App::q("DELETE FROM ws_docs WHERE ws_id=9");'; echo 0 > "$A/storage/restored_at"
printf '\n\n%s\n' "$KEY" | php "$A/restore_bale.php" host >/dev/null || { echo "::error::host restore"; exit 1; }
[ "$(php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT COUNT(*) c FROM ws_docs WHERE ws_id=9")["c"];')" = 3 ] || { echo "::error::host restore incomplete"; exit 1; }
kill $R1 2>/dev/null; echo "✓ 5-minute host sync + restore"
# آزمایش بدون تغییر (tazmin-backup-test)
php -S 127.0.0.1:8099 "$MB" >/dev/null 2>&1 & RM=$!; sleep 1; export TZ_BALE_API=http://127.0.0.1:8099
php -S 127.0.0.1:8095 -t $HT/h1/public_html >/dev/null 2>&1 & R1=$!; sleep 1
php -r 'require "'"$A"'/bootstrap.php"; App::q("INSERT INTO ws_docs (ws_id,col,rid,data,rev,by_user,deleted,updated) VALUES (9,\"inv\",\"bk4\",\"D4\",4,1,0,?)",[time()]);'
OUT=$(printf '\n\n%s\n' "$KEY" | php "$A/restore_bale.php" verify 2>&1) || { echo "$OUT"; echo "::error::backup verify"; exit 1; }
echo "$OUT" | grep -q "آزمایش کامل قبول شد" || { echo "$OUT"; echo "::error::verify msg"; exit 1; }
[ "$(php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT COUNT(*) c FROM ws_docs WHERE ws_id=9")["c"];')" = 4 ] || { echo "::error::verify changed data"; exit 1; }
printf '\n\n%s\n' "AAAA$KEY" | php "$A/restore_bale.php" verify >/dev/null 2>&1 && { echo "::error::verify wrong key"; exit 1; }
K12="1) ${KEY:0:22}|2) ${KEY:22:22}"
printf '\n\n%s\n' "$K12" | php "$A/restore_bale.php" verify >/dev/null 2>&1 || { echo "::error::verify key pieces"; exit 1; }
KT=$(php -r '$k=$argv[1]; $m=["l"=>"1","I"=>"l","1"=>"I","O"=>"0","0"=>"O","S"=>"5","5"=>"S","B"=>"8","8"=>"B","Z"=>"2","2"=>"Z","c"=>"C","C"=>"c","k"=>"K","K"=>"k","x"=>"X","X"=>"x"]; $n=0; for($i=0;$i<43&&$n<2;$i++) if(isset($m[$k[$i]])){$k[$i]=$m[$k[$i]];$n++;} echo substr($k,0,22),"|",substr($k,22,22);' "$KEY")
OUT=$(printf '\n\n%s\n' "$KT" | php "$A/restore_bale.php" verify 2>&1) || { echo "$OUT"; echo "::error::verify typo fix"; exit 1; }
echo "$OUT" | grep -q "خودکار درست شد" || { echo "$OUT" | head -3; echo "::error::typo not detected"; }
kill $R1 $RM 2>/dev/null; unset TZ_BALE_API; echo "✓ backup test (no changes)"
# بستهٔ کامل دو بار در روز + لینک مستقیم + بازیابی از فایل‌ها
cnt(){ php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT COUNT(*) c FROM ws_docs WHERE ws_id=9")["c"];'; }
php "$A/cron.php" pkg quiet | grep -q '"ok":true' || { echo "::error::pkg build"; exit 1; }
SEC=$(php -r 'require "'"$A"'/bootstrap.php"; require_once "'"$A"'/lib/balebk.php"; echo pkg_secret();')
curl -s "http://127.0.0.1:$P/v1/bkdl/$SEC/list" | grep -q 'tazmin-backup-' || { echo "::error::pkg list"; exit 1; }
[ "$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$P/v1/bkdl/0000$SEC")" = 404 ] || { echo "::error::pkg wrong secret"; exit 1; }
PD=$(mktemp -d); curl -s -o "$PD/x.zip" -D "$PD/h" "http://127.0.0.1:$P/v1/bkdl/$SEC"; grep -qi 'filename="tazmin-backup-' "$PD/h" || { echo "::error::pkg download"; exit 1; }
mv "$PD/x.zip" "$PD/$(grep -oi 'tazmin-backup-[0-9-]*\.zip' "$PD/h" | head -1)"; unzip -l "$PD"/tazmin-backup-*.zip | grep -q '2-data/data.tzp' || { echo "::error::pkg layout"; exit 1; }
php -r 'require "'"$A"'/bootstrap.php"; App::q("DELETE FROM ws_docs WHERE ws_id=9");'
printf '\n\n%s\n' "$K12" | php "$A/restore_bale.php" files "$PD" >/tmp/rf.log 2>&1 || { cat /tmp/rf.log; echo "::error::restore files (pkg)"; exit 1; }
[ "$(cnt)" = 4 ] || { cat /tmp/rf.log; echo "::error::restore files (pkg) incomplete $(cnt)"; exit 1; }
NB="$(php -r 'echo sys_get_temp_dir();')/mockbale/named"; ls "$NB"/tz-M-cust-*.tzp >/dev/null 2>&1 || { echo "::error::mock named"; exit 1; }
php -r 'require "'"$A"'/bootstrap.php"; App::q("DELETE FROM ws_docs WHERE ws_id=9");'
printf '\n\n%s\n' "$K12" | php "$A/restore_bale.php" files "$NB" >/tmp/rf2.log 2>&1 || { cat /tmp/rf2.log; echo "::error::restore files (bale)"; exit 1; }
[ "$(cnt)" -ge 2 ] || { cat /tmp/rf2.log; echo "::error::restore files (bale) incomplete $(cnt)"; exit 1; }
echo "✓ twice-daily package + direct link + restore from files"
# بدون بله: اتصال دوباره به هاست ذخیره روی «سرور تازه» با اثبات کلید و بازیابی
php -S 127.0.0.1:8095 -t $HT/h1/public_html >/dev/null 2>&1 & R1=$!; sleep 1
php -r 'require "'"$A"'/bootstrap.php"; App::q("INSERT INTO ws_docs (ws_id,col,rid,data,rev,by_user,deleted,updated) VALUES (9,\"inv\",\"bk5\",\"D5\",5,1,0,?)",[time()+5]);'; sleep 1
php "$A/cron.php" hostsync | grep -q '"ok":true' || { echo "::error::hostsync before adopt"; exit 1; }
php -r 'require "'"$A"'/bootstrap.php"; var_export(hosts_cfg_push());' | grep -q true || { echo "::error::cfg push"; exit 1; }
N0=$(cnt); mv "$A/storage/hosts.enc" /tmp/hosts.enc.bak; php -r 'require "'"$A"'/bootstrap.php"; App::q("DELETE FROM ws_docs WHERE ws_id=9");'
touch $HT/h1/public_html/abcdefgh12341/index.php
printf '\n%s|%s\n%s\n' "http://127.0.0.1:8095" "abcdefgh12341" "AAAA${KEY:4:40}" | TZ_HOSTS_TEST=1 php "$A/restore_bale.php" hostonly >/dev/null 2>&1 && { echo "::error::adopt with wrong key"; exit 1; }
printf '\n%s|%s\n%s\n' "http://127.0.0.1:8095" "abcdefgh12341" "$K12" | TZ_HOSTS_TEST=1 php "$A/restore_bale.php" hostonly >/tmp/ho.log 2>&1 || { cat /tmp/ho.log; echo "::error::hostonly restore"; exit 1; }
[ "$(cnt)" -ge "$N0" ] && [ "$(php -r 'require "'"$A"'/bootstrap.php"; echo App::one("SELECT COUNT(*) c FROM ws_docs WHERE ws_id=9 AND rid=\"bk5\"")["c"];')" = 1 ] || { cat /tmp/ho.log; echo "::error::hostonly incomplete $(cnt)/$N0"; exit 1; }
grep -rqs "'pk'" $HT/h1 || { echo "::error::receiver has no pk (challenge untested)"; exit 1; }
php "$A/cron.php" hostsync | grep -q '"ok":true' || { echo "::error::hostsync after adopt"; exit 1; }
kill $R1 2>/dev/null; echo "✓ restore from storage host without Bale (key proof)"
if grep -E "PHP (Fatal|Parse|Warning|Deprecated)" /tmp/php-api.log /tmp/php-adm.log | grep -v "JIT"; then echo "::error::PHP errors in log"; exit 1; fi
echo "server smoke OK"
