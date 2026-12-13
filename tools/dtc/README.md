# Base offline de descrições de DTC (pt-BR)

Descrições em português do Brasil dos códigos de falha (DTC) **genéricos**
definidos pela SAE J2012 / ISO 15031-6, usadas pelo `capo::dtc::describe()`
sem acesso à internet.

## Arquivos

- `generic_dtc_ptbr.tsv`: fonte da verdade. UTF-8, ordenado por código (ordem
  ASCII), linhas com `#` são comentários. Seis colunas separadas por TAB:

  | Coluna | Conteúdo |
  |---|---|
  | código | `^[PCBU][0-3][0-9A-F]{3}$` |
  | descrição | texto pt-BR exibido ao mecânico |
  | título de referência | título em inglês nas fontes, usado na validação |
  | fontes | ids de `sources.toml`, separados por vírgula |
  | situação | `validado`, `revisado`, `corrigido`, `incluido` ou `referencia_insuficiente` |
  | nota | observação livre (pode ficar vazia) |

- `sources.toml`: fontes de referência, cada uma com URL, commit fixo, licença
  e sha256 dos arquivos consultados. O TSV só pode citar fontes declaradas
  aqui; fontes descartadas ficam em `[discarded.*]` com o motivo.
- `audit/`: registros da auditoria de 2026-12-13.
  - `2026-12-13_auditoria_603.csv`: as 603 entradas originais com a situação
    apurada.
  - `2026-12-13_alteracoes.csv`: o que mudou em cada código, com a descrição
    anterior preservada.
- `gen_dtc_table.py`: valida o TSV e gera
  `core/src/dtc/dtc_descriptions_table.inc`. Verifica:
  - formato do código e ausência de códigos repetidos;
  - ordenação;
  - fontes conhecidas;
  - pelo menos 2 fontes para qualquer situação diferente de
    `referencia_insuficiente`;
  - descrição em UTF-8, sem aspas nem barras invertidas.

## Como regenerar

Depois de editar o TSV:

```sh
python3 tools/dtc/gen_dtc_table.py           # reescreve o .inc
python3 tools/dtc/gen_dtc_table.py --check   # falha se o .inc estiver desatualizado
```

O `--check` também roda no `ctest` (teste `dtc_table_up_to_date`, precisa de
Python 3.11+). Faça commit do TSV e do `.inc` juntos. Nunca edite o `.inc` à
mão.

## Critérios para incluir ou alterar um código

- Só códigos genéricos padronizados (P0xxx, P2xxx, P34xx-P3Fxx, C0/B0/U0 e
  C3/B3/U3).
- O significado precisa estar em pelo menos duas fontes de `sources.toml`.
  Com uma só fonte, a situação é `referencia_insuficiente` e
  `capo::dtc::lookup()` devolve `confirmed = false`.
- Não gere séries por extrapolação. Por exemplo, P026A não continua P0269: cada
  código hexadecimal tem significado próprio na J2012. Esse erro causou 46 das
  49 correções da auditoria.
- Não complete qualificadores (banco, sensor, letra) por inferência: use o
  título da referência.
- Ao corrigir uma descrição, registre o texto anterior em `audit/`.
- Teste o significado em `core/tests/dtc_meaning_test.cpp`, não só o formato.

## Limites conhecidos

- A norma oficial (SAE J2012-DA) não foi consultada; as fontes são bases
  abertas com commit fixo. Testes passando não tornam a base completa nem
  oficial.
- A descrição é o significado **genérico**. Uma montadora pode documentar o
  mesmo código de forma diferente para um veículo; a interface deve apresentar
  o texto como "significado genérico".
- C0050 tem uma única fonte (`referencia_insuficiente`).
- A terminologia pt-BR de P0170-P0175 e P0660-P0662 tem melhorias pendentes
  (seção F da auditoria, ainda não aplicada).

## O que NÃO está coberto

- Códigos específicos de montadora: P1xxx, P3000-P33FF, B1xxx/B2xxx,
  C1xxx/C2xxx e U1xxx/U2xxx. O mesmo número tem significados diferentes em
  cada fabricante (Fiat, VW, GM, Ford, Renault etc.); `describe()` sempre
  devolve `std::nullopt` para eles e `origin()` os classifica como
  `ManufacturerSpecific`.
- Códigos genéricos menos comuns ainda não traduzidos (a base cobre os mais
  vistos nas oficinas: motor, emissões, ignição, transmissão e comunicação).
