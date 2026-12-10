# Cobertura — 100% de linhas, sem piso e sem resíduo

## Regra

1. **100% das linhas medidas, em cada arquivo.** O gate reprova em qualquer
   `DA:<linha>,0` do `lcov.info`. Não existe piso percentual, não existe
   resíduo tolerado e não existe "arquivo com justificativa abaixo do piso".
2. **Regiões são impressas no log e não decidem.** A contagem de regiões muda
   com a versão do LLVM para a mesma árvore (rustc 1.99: 99,83%; rustc 1.100:
   99,11%, mesmo código e mesmos testes). Um piso de regiões reprova por causa
   do compilador, não do teste.
3. **É proibido trocar tratamento de erro real por descarte silencioso, baixar
   o piso ou declarar resíduo novo para ficar verde.** Se o número não fecha,
   ou falta teste, ou a linha é morta e sai do código. Exclusão de arquivo novo
   exige motivo escrito aqui e revisão.

## Exclusões declaradas (arquivos fora da conta)

| Arquivo | Motivo |
|---|---|
| `src/main.rs` | Glue de bootstrap: monta o subscriber de log, cria o store, dispara o loop de limpeza, o aquecimento de previews e chama `axum::serve`, que só retorna quando o processo termina. Nenhuma decisão de produto mora aqui; a lógica testável está em `lib.rs` e nos módulos. |
| `/registry/` (dependências) | Código de terceiros: linhas que o `llvm-cov` atribui à expansão de macros de dependências não são deste repositório. |

Qualquer outra exclusão precisa entrar nesta tabela com o motivo, e não pode
esconder regra de negócio. Ramo novo que exista porque o código pode falhar
precisa de teste que provoque a falha real.

## Como o gate mede

`.github/workflows/ci.yml` roda `cargo llvm-cov --all-targets --lcov` e passa o
`lcov.info` para `scripts/coverage-gate.py`. O script:

- ignora `src/main.rs` e `/registry/`;
- reprova em toda linha com contagem zero, nomeando `arquivo:linha` e a
  correção (teste que executa a linha, ou remoção da linha morta);
- reprova se não houver linha instrumentada;
- imprime no log quantas linhas instrumentadas não têm linha de origem no
  arquivo (`LF` menos linhas `DA`), para o número não ser lido como "100% de
  tudo". Hoje são 118 com rustc 1.99.0 (91 no CI, rustc 1.100.1): expansão de macros de
  `tracing` e caminhos de pânico de `expect` de invariante. Nenhum teste as alcança, e o gate não finge que
  alcança nem as usa para afrouxar a conta das linhas reais.

O CI roda `scripts/coverage-gate.py --self-test` antes da medição real: o gate
precisa falhar num `lcov` com linha descoberta e passar num `lcov` com cobertura
completa, ou o job para antes de medir a árvore.

Local: `cargo llvm-cov --all-targets --lcov --output-path lcov.info && python3
scripts/coverage-gate.py lcov.info`.

## Por que a decisão usa o lcov e não o resumo do `llvm-cov`

O resumo de `cargo llvm-cov report` conta linhas que **não existem no arquivo**
— trechos de expansão de macro e caminho de pânico de `expect` de invariante —
e desconta 4 delas como "sem cobertura". Em 2026-11-13 e de novo em
2026-12-10: `--html` mostra **0** linhas `uncovered`, `--lcov` não tem nenhuma
`DA:...,0`, o `--json` não tem nenhum segmento com `count == 0` e
`--show-missing-lines` não imprime linha nenhuma. Medição de 2026-12-10 com
rustc 1.99.0: **2.345 linhas mapeadas, 2.345 cobertas (100%)**, 118 sem linha de
origem, enquanto o resumo diz 2.463 linhas com 4 perdidas (2.424 no CI, rustc
1.100.1) e 99,83% de regiões.

Por isso o gate conta linhas reais (`DA`) e não o resumo. Antes, o resumo mandava
no número e o job tolerava 4 linhas de resíduo declarado; agora não há resíduo:
uma linha real sem teste reprova, e a linha fantasma do resumo não entra na
conta.

## Histórico

- 2026-12-10: piso de 99,85% (linhas e regiões) substituído por 100% de linhas,
  por decisão do dono. O gate anterior tolerava 4 linhas de resíduo e deixava
  regiões fora; as duas coisas saíram.
- 2026-11-13: resíduo de 4 linhas declarado para o piso de 99,85%.
- 2026-11-11: gate criado (PR #13) com piso de 99,85% em linhas e regiões; nunca
  passou no CI, porque o piso estava acima do teto aritmético da árvore.

## Reverter

`git revert` deste commit devolve o gate por resumo com o resíduo de 4 linhas.
Não edite o piso nem o resíduo à mão: a regra é 100%.
