# Changelog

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
