#!/usr/bin/env bash
# Legt das Test-Konto für den Launcher an, oder gibt ihm ein neues Passwort, und gibt die
# Zeilen für src-tauri/api.env aus. Läuft im Container CT 122, vom PC aus (Git Bash):
#
#   ssh host1 'pct exec 122 -- bash -s' < scripts/dev-test-account.sh > src-tauri/api.env
#
# stdout enthält NUR die vier Zeilen für api.env, Meldungen gehen nach stderr.
# Schlüssel und Passwort stehen nie in einer Befehlszeile (nicht in `ps` sichtbar).
# Das Skript liest nichts von stdin: dort steht bei `bash -s` das Skript selbst.
set -euo pipefail

ENV_FILE=/opt/supabase/.env
GATEWAY=http://localhost:8000
# Die Adresse dieses Containers im Heimnetz: die, über die er ins Netz geht.
LAN_URL=http://$(ip -4 route get 1.1.1.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p'):8000
EMAIL=launcher-dev@example.test
USERNAME=launcher_dev

value() { grep -m1 "^$1=" "$ENV_FILE" | cut -d= -f2-; }
publishable=$(value SUPABASE_PUBLISHABLE_KEY)
secret=$(value SUPABASE_SECRET_KEY)
if [ -z "$publishable" ] || [ -z "$secret" ]; then
  echo "SUPABASE_PUBLISHABLE_KEY oder SUPABASE_SECRET_KEY fehlt in $ENV_FILE" >&2
  exit 1
fi

password=$(openssl rand -hex 16)

user_id=$(docker exec supabase-db psql -U supabase_admin -d postgres -tAc \
  "select id from auth.users where email = '$EMAIL'")

if [ -z "$user_id" ]; then
  method=POST
  path=/auth/v1/admin/users
  body=$(printf '{"email":"%s","password":"%s","email_confirm":true,"user_metadata":{"username":"%s"}}' \
    "$EMAIL" "$password" "$USERNAME")
  echo "Lege $EMAIL an" >&2
else
  method=PUT
  path=/auth/v1/admin/users/$user_id
  body=$(printf '{"password":"%s","email_confirm":true}' "$password")
  echo "$EMAIL gibt es schon, setze ein neues Passwort" >&2
fi

status=$(curl -sS -o /dev/null -w '%{http_code}' -X "$method" "$GATEWAY$path" \
  -H @<(printf 'apikey: %s\nAuthorization: Bearer %s\nContent-Type: application/json\n' "$secret" "$secret") \
  --data-binary @<(printf '%s' "$body"))
if [ "$status" != 200 ] && [ "$status" != 201 ]; then
  echo "Anlegen/Ändern fehlgeschlagen: HTTP $status" >&2
  exit 1
fi

printf 'GAMENEST_API_URL=%s\n' "$LAN_URL"
printf 'GAMENEST_PUBLISHABLE_KEY=%s\n' "$publishable"
printf 'GAMENEST_TEST_EMAIL=%s\n' "$EMAIL"
printf 'GAMENEST_TEST_PASSWORD=%s\n' "$password"
