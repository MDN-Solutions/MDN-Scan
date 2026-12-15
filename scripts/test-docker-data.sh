#!/usr/bin/env bash
# Checks that the runtime container creates and keeps the SQLite database, the
# ECU calibration files (two read-only copies) and PDF reports in a host
# folder bind-mounted at /data, as the person who owns the folder, without
# network and without root; and that the image has the three command-line
# programs and nothing of Godot. Uses a new temporary folder (never
# ./data) and removes only that folder.
#
# Needs the runtime image: docker compose build runtime
set -euo pipefail

cd "$(dirname "$0")/.."

data="$(mktemp -d)"
trap 'rm -rf -- "${data}"' EXIT
export MDN_DATA_DIR="${data}" MDN_UID="$(id -u)" MDN_GID="$(id -g)"

run() { docker compose run --rm --no-deps runtime "$@"; }
fail() {
    echo "FALHOU: $*" >&2
    exit 1
}

echo "== km init cria o banco em /data"
out="$(run km init --db /data/mdn.db)"
echo "${out}"
grep -q "Banco de dados criado" <<<"${out}" || fail "init não criou o banco"
[[ -f "${data}/mdn.db" ]] || fail "o banco não apareceu na pasta do host"
[[ "$(stat -c %u "${data}/mdn.db")" == "${MDN_UID}" ]] || fail "dono do arquivo não é o usuário do host"

echo "== o banco continua lá depois que o container é removido; init de novo não altera nada"
out="$(run km init --db /data/mdn.db)"
grep -q "nada foi alterado" <<<"${out}" || fail "segundo init: ${out}"

echo "== comandos de leitura usam o banco persistido"
set +e
out="$(run km history --vehicle-id 1 --db /data/mdn.db 2>&1)"
code=$?
set -e
# Empty database: the vehicle does not exist yet, but the database does.
[[ ${code} -eq 1 ]] && grep -q "Veículo nº 1 não encontrado" <<<"${out}" ||
    fail "history: código ${code}: ${out}"

echo "== os três executáveis estão na imagem"
for tool in mdn-scan mdn-scan-km mdn-scan-remap; do
    out="$(docker compose run --rm --no-deps --entrypoint "${tool}" runtime --version)"
    echo "${out}"
    [[ "${out}" == "${tool} "* ]] || fail "${tool} --version: ${out}"
done
for tool in km remap; do
    docker compose run --rm --no-deps runtime "${tool}" --help >/dev/null ||
        fail "mdn-scan ${tool} --help"
done

echo "== sem Godot nem GDExtension na imagem"
found="$(docker compose run --rm --no-deps --entrypoint sh runtime -c \
    'find / -xdev \( -iname "*godot*" -o -name "libext_data*" -o -name "*.gdextension" \) -print 2>/dev/null | head -5')"
[[ -z "${found}" ]] || fail "arquivos do Godot na imagem: ${found}"

echo "== remap: projeto, arquivos ORI/MOD, cópia de reserva e PDF em /data"
# Synthetic files (Intel HEX ORI and BIN MOD), never real calibrations.
printf ':020000040800F2\n:04000000DEADBEEFC4\n:020004000102F7\n:0400000508000101ED\n:00000001FF\n' \
    >"${data}/ori.hex"
printf '\336\255\000\357\001\002\007' >"${data}/mod.bin"
remap() { run remap "$@" --db /data/mdn.db; }
remap init >/dev/null
remap new --name "Projeto de teste" --plate ABC1D23 --ecu-model EDC17C64 >/dev/null
remap import --project 1 --role ori --file /data/ori.hex >/dev/null
remap import --project 1 --role mod --file /data/mod.bin --base 0x08000000 >/dev/null
out="$(remap compare --project 1 --mod 2)"
grep -q "Bytes alterados: 1 byte" <<<"${out}" || fail "compare: ${out}"
mkdir -p "${data}/relatorios"
remap report --project 1 --output /data/relatorios/remap.pdf >/dev/null
pdf="${data}/relatorios/remap.pdf"
[[ -f "${pdf}" ]] || fail "o PDF não apareceu na pasta do host"
[[ "$(head -c 5 "${pdf}")" == "%PDF-" ]] || fail "o arquivo gerado não é PDF"
[[ "$(stat -c %u "${pdf}")" == "${MDN_UID}" ]] || fail "dono do PDF"
store="${data}/mdn-arquivos-ecu"
copies="$(find "${store}/objects" "${store}/backup" -type f | wc -l)"
[[ "${copies}" == 4 ]] || fail "esperadas 4 cópias (2 arquivos × principal e reserva): ${copies}"
if find "${store}" -type f -perm /222 | grep -q .; then
    fail "cópias armazenadas graváveis"
fi
[[ "$(stat -c %u "${store}")" == "${MDN_UID}" ]] || fail "dono da pasta de arquivos"

echo "== em um container novo, o projeto e as cópias continuam íntegros"
out="$(remap verify)"
grep -q "todas as cópias íntegras" <<<"${out}" || fail "verify: ${out}"
out="$(remap history --project 1)"
grep -q "Comparação gravada" <<<"${out}" || fail "history: ${out}"

echo "== o programa não roda como root"
uid="$(docker compose run --rm --no-deps --entrypoint id runtime -u)"
[[ "${uid}" == "${MDN_UID}" && "${uid}" != 0 ]] || fail "uid no container: ${uid}"

echo "== pasta inexistente é erro (o Docker não cria uma pasta do root)"
missing="${data}/nao-existe"
if MDN_DATA_DIR="${missing}" docker compose run --rm --no-deps runtime --version >/dev/null 2>&1; then
    fail "o container iniciou sem a pasta de dados"
fi
[[ ! -e "${missing}" ]] || fail "a pasta inexistente foi criada"

echo "OK: banco, projeto de calibração, cópias e PDF criados e persistidos em ${data}"
