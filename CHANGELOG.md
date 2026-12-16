# Changelog

## [0.4.0](https://github.com/MDN-Solutions/MDN-Scan/compare/v0.3.0...v0.4.0) (2026-12-16)


### Features

* adiciona backup do banco, relatório genérico e ponte com o Godot ([40c555b](https://github.com/MDN-Solutions/MDN-Scan/commit/40c555b58b9b60622865137a16028f9840f83c5e))


### Bug Fixes

* **data:** apaga também do WAL e de bancos antigos os registros excluídos ([2a495dc](https://github.com/MDN-Solutions/MDN-Scan/commit/2a495dc210de674478e900b72087c8c564a944d5))
* **data:** repete a limpeza de registros excluídos até ela terminar ([88d1c7e](https://github.com/MDN-Solutions/MDN-Scan/commit/88d1c7e0eb982cb46a200a13b654f8d06729baeb))
* **data:** tira registros apagados do backup e compara todo o esquema na importação ([d3d8720](https://github.com/MDN-Solutions/MDN-Scan/commit/d3d8720262e843f9ce2e7f694c20c3fe6afc3e74))

## [0.3.0](https://github.com/MDN-Solutions/MDN-Scan/compare/v0.2.0...v0.3.0) (2026-12-15)


### Features

* adiciona análise de quilometragem, arquivos de remap e ambiente Docker ([45de03b](https://github.com/MDN-Solutions/MDN-Scan/commit/45de03be1d17076eb1dd992d7d47ad3ae687d5b5))
* adiciona análise de quilometragem, arquivos de remap e ambiente Docker ([f9b9b87](https://github.com/MDN-Solutions/MDN-Scan/commit/f9b9b87de2d80264c51d5dfaeab78d86e6c396fd))
* **core:** implement OBD-II diagnostic engine ([8367b09](https://github.com/MDN-Solutions/MDN-Scan/commit/8367b0964bc97489cd72bdb16c5bde059845e380))
* **data:** add scan persistence and PDF reports ([4aa3a52](https://github.com/MDN-Solutions/MDN-Scan/commit/4aa3a521d1f4384991c2f24cc16e33de8bc73ad1))
* **data:** cadastra veículos e aceita a placa nos comandos de quilometragem ([b2a21e3](https://github.com/MDN-Solutions/MDN-Scan/commit/b2a21e3645947f60508b6687497690161cabbaca))
* **dtc:** expand and audit diagnostic code database ([2b2a29a](https://github.com/MDN-Solutions/MDN-Scan/commit/2b2a29a22480fbddc6ee65606237c9b7362d0c35))
* **godot:** configure diagnostic extensions ([46a9489](https://github.com/MDN-Solutions/MDN-Scan/commit/46a948995382e8ccbe4f5e834c6d44c5f9a9cde3))
* **obd:** adiciona leitura de Freeze Frame OBD-II (serviço 02) ([307bee4](https://github.com/MDN-Solutions/MDN-Scan/commit/307bee42878f3c31bd91a1fe3390897f5fbb27dc))
* **obd:** suporte a Freeze Frame OBD-II (Serviço 02) ([add1c6e](https://github.com/MDN-Solutions/MDN-Scan/commit/add1c6ee280aac1f2bf87bb67d01d3fee44097f4))


### Bug Fixes

* **core:** compila com MSVC e resolve os alertas do CodeQL no núcleo ([d3b2f92](https://github.com/MDN-Solutions/MDN-Scan/commit/d3b2f92b4a398af44748e759f6c57c447b09ad33))
* **core:** keep the scan JSON valid UTF-8 whatever the adapter sends ([f5955a2](https://github.com/MDN-Solutions/MDN-Scan/commit/f5955a2383cd58c37b65ff42a92c4710f88d6345))
* **core:** lê a variável de ambiente do teste de integração sem getenv no MSVC ([0053130](https://github.com/MDN-Solutions/MDN-Scan/commit/0053130463208ae36bb7818e526d1b2d9b20c1de))
* **data:** detecta km adulterado no banco e protege a saída do terminal ([6ad61dd](https://github.com/MDN-Solutions/MDN-Scan/commit/6ad61ddc1bc97c8dd43e4350e74a8907b0e4555c))
* **data:** troca ttf-parser (sem manutenção) por skrifa ([24fa73a](https://github.com/MDN-Solutions/MDN-Scan/commit/24fa73ae28ef11fd5b906ec38f7f2210daba4653))
* **data:** update rusqlite to 0.41 for the bundled SQLite fix ([09f2234](https://github.com/MDN-Solutions/MDN-Scan/commit/09f223495214643bef1bac8db9613cd0ce604a23))
* **dtc:** fixing clang tidy ([a4fec19](https://github.com/MDN-Solutions/MDN-Scan/commit/a4fec196d9345f32dc259f0fa2c8c1710597c72e))
* **obd:** corrige a ordem PID/frame do Freeze Frame e resolve o conflito ([d8ed6cf](https://github.com/MDN-Solutions/MDN-Scan/commit/d8ed6cf48f6fa69ca6c8ba2381ceebc9ad141107))

## [0.2.0](https://github.com/MDN-Solutions/MDN-Scan/compare/v0.1.0...v0.2.0) (2026-12-14)


### Features

* **core:** add the OBD-II diagnostic engine, scan persistence and PDF reports ([ee2d30c](https://github.com/MDN-Solutions/MDN-Scan/commit/ee2d30c37037c7c5b288b5cc73a410e4a91d450f))
* **core:** implement OBD-II diagnostic engine ([01fcda9](https://github.com/MDN-Solutions/MDN-Scan/commit/01fcda9fe26af71839bf811d47354c10e4e964a6))
* **data:** add scan persistence and PDF reports ([e9089b7](https://github.com/MDN-Solutions/MDN-Scan/commit/e9089b766f5045c66ac89181c056737bf18faeb2))
* **dtc:** expand and audit diagnostic code database ([7e8562e](https://github.com/MDN-Solutions/MDN-Scan/commit/7e8562e5244371c62d3addf33d2af801033d5a22))
* **godot:** configure diagnostic extensions ([46b030a](https://github.com/MDN-Solutions/MDN-Scan/commit/46b030a764ef8335876ed4e9a0f4a34d0928b487))
* implementa criacao, validacao e formatacao do DTC ([ca62a87](https://github.com/MDN-Solutions/MDN-Scan/commit/ca62a8726a3eaa56e612d3c29528af211159befa))
* implementa criacao, validacao e formatacao do DTC ([e034718](https://github.com/MDN-Solutions/MDN-Scan/commit/e034718891e45bc01cae9cd025dee0695d3177e5))


### Bug Fixes

* **core:** compila com MSVC e resolve os alertas do CodeQL no núcleo ([3d6f57b](https://github.com/MDN-Solutions/MDN-Scan/commit/3d6f57b5a2bb6e503aa21e1b72201ee27e37ead1))
* **core:** keep the scan JSON valid UTF-8 whatever the adapter sends ([52d2c89](https://github.com/MDN-Solutions/MDN-Scan/commit/52d2c89464f98f67a296cf792a6940a50009a789))
* **core:** lê a variável de ambiente do teste de integração sem getenv no MSVC ([ef1a739](https://github.com/MDN-Solutions/MDN-Scan/commit/ef1a73957b98800984e6d0fbba9798a817d414d7))
* **data:** troca ttf-parser (sem manutenção) por skrifa ([3e28ab3](https://github.com/MDN-Solutions/MDN-Scan/commit/3e28ab30ee3b35849d3e65a15b522e88c53fc3c2))
* **data:** update rusqlite to 0.41 for the bundled SQLite fix ([77d1024](https://github.com/MDN-Solutions/MDN-Scan/commit/77d102471dc851ed92cd53d39eba96ad4b68f542))
* **dtc:** address clang-tidy warnings ([d6c404e](https://github.com/MDN-Solutions/MDN-Scan/commit/d6c404e211a83c9624f6d4cd2b9286009707bf22))
* **dtc:** correct clang-tidy suppressions ([47264d2](https://github.com/MDN-Solutions/MDN-Scan/commit/47264d2e10a2ed131bec50890df66ac4ca17f4d5))
* **dtc:** make create method public ([c261a67](https://github.com/MDN-Solutions/MDN-Scan/commit/c261a6788bd06f90251ad62e6d8ca82956104ff5))
