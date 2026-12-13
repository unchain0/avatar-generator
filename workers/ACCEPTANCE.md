# Checklist de aceite — avatares em Workers

Versão do `workers/` do repositório. A lista de 36 itens é a do inbox da QA
(`ACCEPTANCE.md`, 12/12/2026). Regra mantida: cada item é executado na URL
publicada do Worker, em aba limpa, com evidência; item não executado é
**BLOCKED**, nunca PASS.

## Estado

Nenhum item foi executado na URL publicada: o Worker ainda não foi implantado.
Todos os 36 estão **BLOCKED**. O token da conta foi validado em 13/12/2026 e a
KV `SESSIONS` foi criada (`962011bdfb7b4888b07e8a638ca89c7c`), mas a conta está
no plano Workers Free e o R2 não está habilitado: `wrangler r2 bucket create`
falha com `Please enable R2 through the Cloudflare Dashboard` (código 10042), e
habilitar R2 é um passo de painel/conta. Sem bucket não há geração. O que foi
provado localmente está na seção *Evidência local*, que não substitui a
execução na URL.

Conta de destino: `839e08c476ea2fb576b88a2f69545a4b` (subdomínio
`cloudflare-0m09l`), zona `unchain0.com` ativa. Nenhuma rota foi
anexada e o DNS de `avatar.unchain0.com` continua no VPS.

Pré-condição de plano: Workers Paid (US$ 5/mês). No Free, o orçamento é 50
subrequests por invocação e cada avatar custa 2 (uma busca + uma escrita no R2),
então o maior lote que cabe é 25. O formulário, o hint e a mensagem de erro
dizem 25; `count=50` custa 100 e responde o 503 tipado
(`batch needs 100 subrequests but the invocation budget is 50`). Sem Paid o
lote acima de 25 falha por desenho, não por bug.

## A. Disponibilidade e borda

1. `GET /healthz` → 200, corpo `ok`. BLOCKED
2. `GET /` → 200 `text/html; charset=utf-8`, CSP, HSTS, `X-Frame-Options: DENY`,
   `Referrer-Policy`, `Permissions-Policy` presentes (mesmos valores da VPS). BLOCKED
3. `GET /` sem cookie → `Set-Cookie: avatar_session_id=...; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=604800`. BLOCKED.
   O `6048` da checklist não é o valor da VPS: `src/handlers.rs` calcula
   `MAX_TTL_DAYS * 24 * 60 * 60` = 604800, e o Worker usa o mesmo cálculo.
4. `GET /static/style.css` e `GET /static/app.js` → 200 com o mesmo sha256 da VPS. BLOCKED
5. `GET /favicon.ico` → 200. BLOCKED
6. Nenhuma requisição a CDN externa no carregamento da página (só `'self'`). BLOCKED

## B. Geração

7. `POST /generate` count=3, seed fixa, set1, bg none, size 200 → 200 JSON com 3
   avatares, `id` UUIDv7, `seed` sha256 de 64 hex, `expires_at` = agora + 1 dia. BLOCKED
8. Mesma seed fixa em duas chamadas → mesmos `seed` derivados (determinismo igual
   ao da VPS). BLOCKED
9. count=25 → 25 avatares em < 10 s, sem 1102/1101, com no máximo 6 buscas ao
   upstream em voo; count=50 → 503
   `batch needs 100 subrequests but the invocation budget is 50`; count=0 e
   count=51 → 400 com `error` legível. BLOCKED
10. size fora de {50,100,200,300,400,500,640,800,1024} → 400. BLOCKED
11. seed com 129 chars → 400; set `set9` → 400; background `bg9` → 400. BLOCKED
12. 61 POSTs no mesmo minuto, mesmo IP → o 61º responde 429 (`rate limit exceeded`). BLOCKED
13. Limite de sessão: 101 avatares na mesma sessão → 400 com mensagem de limite. BLOCKED

## C. Galeria e arquivos

14. `GET /` após gerar 3 → o HTML contém os 3 cards da sessão, na ordem da VPS. BLOCKED
15. `GET /avatar/<id>` → 200 `image/png`, bytes idênticos ao objeto no R2, cache
    `immutable` como na VPS. BLOCKED
16. `GET /avatar/<id>` de outra sessão → 404 (não confirma existência). BLOCKED
17. `GET /download/<id>` → 200 `image/png` com `Content-Disposition: attachment`. BLOCKED
18. `GET /download-all` com 3 avatares → 200 `application/zip`, nome `avatars.zip`,
    zip válido (`unzip -t`), 3 PNGs dentro, bytes iguais aos individuais. BLOCKED
19. `DELETE /avatar/<id>` → card some do HTML e o objeto sai do R2; segunda
    chamada → 404. BLOCKED
20. `POST /clear-all` → galeria vazia no HTML e 0 objetos da sessão no R2. BLOCKED
21. `GET /preview?set=set1&background=none&size=300` → 200 `image/png`, e a mesma
    URL repetida não bate no upstream (cache no R2). BLOCKED

## D. Expiração e persistência

22. Avatar com `ttl_days=1` → `expires_at` correto; cron `*/10` remove o objeto
    depois do vencimento (prova: objeto criado com `expires_at` no passado,
    próximo tick some; log do Worker sem erro). BLOCKED
23. Worker reciclado (nova isolate) → a galeria da sessão continua no HTML (estado
    em KV/R2, não em memória). BLOCKED
24. `wrangler tail` durante todo o checklist: nenhuma exceção não tratada, nenhum
    `500` do runtime, nenhum erro de binding. BLOCKED

## E. UI e acessibilidade (paridade percebida)

25. Aba limpa, screenshot: mesma estrutura visual da VPS (lado a lado com
    `baseline-vps/root.png`), PT-BR padrão. BLOCKED
26. Gerar pelo formulário (botão Gerar) → cards aparecem após o reload, sem erro
    no console. BLOCKED
27. Deletar um card pelo botão → confirm + card removido; Limpar tudo → galeria vazia. BLOCKED
28. "Baixar todos" → arquivo baixa com os PNGs corretos. BLOCKED
29. Trocar idioma PT/EN → textos trocam e persistem no reload (cookie `lang`). BLOCKED
30. Teclado: Tab até Gerar, Enter gera; foco visível; axe-core 0 violações. BLOCKED
31. 320px de largura: sem overflow horizontal (reflow 305/305). BLOCKED

## F. Desempenho e corte

32. TTFB do `GET /` ≤ 400 ms (p95 de 10 amostras, de fora, sem cache). BLOCKED
33. Zip dos 100 MiB máximos é streamado: nenhum `1102` por memória (128 MB/isolate). BLOCKED
34. DNS de `avatar.unchain0.com` aponta para o Worker; `dig` e `curl` batem. BLOCKED
35. Rollback ensaiado: registro anterior documentado e reversível em < 1 min. BLOCKED
36. CI do repositório verde com o novo diretório `workers/` (lint, typecheck,
    testes do contrato HTTP) e o job antigo do Docker ainda passando. BLOCKED

## Divergências da implementação (decididas no código)

| Área | VPS (baseline) | Workers | Motivo |
| --- | --- | --- | --- |
| Bytes e índice | disco (`DATA_DIR`) com `index.json` global | R2 `avatars/<id>.png`; KV `session:<id>` com no máximo 100 registros | 128 MB/isolate e item 3 da QA: a galeria lê só a sessão |
| Quotas globais | 10.000 avatares / 1 GiB no índice | não aplicadas; limite de 100 por sessão permanece | sem índice global; o teto por sessão é o caminho quente |
| Expiração | tarefa no processo a cada 10 min | cron `*/10` lista `avatars/` no R2 e apaga o que venceu; a sessão poda na leitura | não há processo longo no Worker |
| Rate limit | 60/min por IP, ponderado pelo `count` | binding de Rate Limiting: 60/min por IP, 1 por requisição (sem peso); prévia 240/min; ZIP 10/min | a API do binding não recebe `delta`; o teto de sessão e o orçamento limitam o lote |
| Subrequests | sem limite de plataforma | `MAX_SUBREQUESTS` (commitado em 50) cobra `fetch` + `put` no R2 (2 por avatar); leituras/escritas de KV não entram na conta; o lote que cabe no Free é 25 | é a aritmética aceita no item 9; KV tem quota própria |
| Índice de sessão | mutex no processo; leitura-escrita atômica | KV sem transação: duas gerações simultâneas na mesma sessão podem perder a última escrita (last-write-wins); a UI desabilita o botão durante o envio | KV não tem compare-and-swap; um Durable Object por sessão é o próximo passo se isso aparecer |
| Vida do índice | arquivo local | `session:<id>` no KV expira 8 dias após a última escrita | não deixa chaves órfãs para sempre |
| ZIP | buffer inteiro em memória | stream: cabeçalho, chunks do R2, descritor, diretório central no fim | itens 18 e 33; nunca `arrayBuffer` do arquivo inteiro |
| Hidratação | bundle Leptos em `/pkg` + `hydrate.js` | HTML do servidor + `app.js`; sem bundle | Leptos SSR exige runtime nativo/Axum, incompatível com wasm32 do Worker |
| Concorrência | semáforo de 10 | ondas de no máximo 6, teto fixo no código e binding que só reduz | limite documentado de 6 conexões por invocação |
| CSP | `script-src 'self'` na VPS | mesmo valor; o `'wasm-unsafe-eval'` que o Axum usa para o bundle Leptos saiu | a página do Worker não instancia wasm, e o valor publicado é o da VPS |
| Idioma | `app.js` da VPS trata os botões PT/EN | o mesmo handler voltou ao `app.js` do repositório, guardado por `data-server-fn` | sem bundle Leptos, o botão de idioma ficaria morto no Worker |

## Evidência local (não substitui a URL publicada)

`cd workers && cargo test` — 31 testes do contrato, todos passando:

- `waves::tests::fifty_against_six_is_nine_waves_with_no_more_than_six_in_flight`
  prova o item 9 na parte de concorrência (ondas 6×8 + 2).
- `budget::tests::a_batch_of_fifty_does_not_fit_the_free_budget` prova o erro
  tipado 503 quando o lote não cabe em 50; `..._fits_the_paid_budget` prova 10.000.
- `budget::tests::the_renderer_url_is_a_secret_not_a_committed_variable` falha se
  `ROBOHASH_BASE_URL` voltar ao `[vars]` (Cloudflare 10053 no deploy).
- `html::tests::the_count_copy_matches_the_free_batch_cap` fixa o teto de 25 no
  formulário, no hint e na mensagem de erro, em PT e EN.
- `zipstream::tests::streamed_archive_unzips_with_every_entry_intact` monta o ZIP
  em chunks, impõe teto de chunk e abre o resultado com o crate `zip`.
- `contract::tests::session_index_prunes_expired_keeps_order_and_caps_at_one_hundred`
  prova o limite de 100 e a ordem da galeria (itens 13 e 14).
- `contract::tests::derive_seed_matches_the_axum_deployment` fixa a derivação da
  VPS (item 8); `upstream_url_matches_the_axum_deployment` fixa a URL do upstream.

`cargo check --target wasm32-unknown-unknown` compila as bindings; `worker-build`
é o gate de bundle do CI. Nada disso abre uma aba na URL publicada.

## Execução local (wrangler dev, 13/12/2026)

Ambiente: Wrangler 4.173.1 + workerd local, R2/KV/Rate Limiting locais. Dois
upstreams, ambos fora do Worker: o espelho `avatar-robohash` da VPS
(`127.0.0.1:18081`, ~3,8 s por render) atrás de um proxy que conta requisições
em voo (`:18082`), e um PNG instantâneo (`:18083`) só para medir o custo do
próprio Worker. `https://robohash.org` respondeu `502` (Cloudflare) de 00:20 a
00:29 UTC deste host para qualquer caminho, enquanto o espelho respondia
`200 image/png`; a build publicada continua apontando para
`https://robohash.org`. Isto é execução real do Worker, mas **não** é a URL
publicada: os itens continuam BLOCKED até a implantação.

Essas execuções locais usaram o orçamento padrão de 10.000 (o `wrangler.toml`
ainda não fixava 50); com o valor commitado, `count=50` responde o 503 tipado.

Contrato da QA (`contract.sh`): light `PASS 20/20`; heavy `PASS 21, FAIL 1`, e o
único FAIL foi a suposição do harness de que o primeiro membro do ZIP é o
primeiro id do último `/generate`. Com 54 avatares na sessão o ZIP vem do mais
novo para o mais antigo, igual à VPS (conferido em produção: 2 ids, ZIP
invertido). Conferência própria: 100 membros, cada sha256 igual ao
`GET /avatar/<id>` correspondente.

| Item | Resultado local |
| --- | --- |
| 1 | `200`, corpo `ok` |
| 2 | `200 text/html; charset=utf-8`; CSP agora idêntico ao da VPS (`script-src 'self'`), HSTS, `X-Frame-Options: DENY`, `Referrer-Policy`, `Permissions-Policy` |
| 3 | `Set-Cookie: avatar_session_id=...; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=604800` (a lista diz 6048; o valor real da VPS é 604800) |
| 4 | `style.css` sha256 igual à VPS; `app.js` com o handler de idioma acrescentado |
| 5 | `200 image/x-icon` e `200 image/svg+xml` |
| 6 | 0 assets externos no HTML |
| 7 | `count=3` → 3 UUIDv7; seed de 64 hex; `expires_at` = agora + 1 dia |
| 8 | mesma seed fixa em duas chamadas → mesmo seed derivado |
| 9 | `count=50` → 50 avatares; pico de 6 requisições em voo medido no upstream; **0,67 s** com upstream instantâneo; 31,8 s contra o espelho, cujo render leva 3,8 s; sem 1102/1101 |
| 10, 11 | `400` com as mesmas mensagens da VPS (size, set9, bg9, seed 129, count 0/51) |
| 12 | 429 na 61ª geração do minuto (3 anteriores + 58ª da série) |
| 13 | 54 avatares na sessão; lote de 50 → `400` com a mensagem de limite |
| 14 | HTML com 3 cards, mais recente primeiro |
| 15, 16 | `200 image/png` 23.883 B `Cache-Control: immutable`; outra sessão → `404` |
| 17, 18 | download com `attachment` e os mesmos bytes; ZIP válido com 100 membros, cada um idêntico ao individual |
| 19, 20 | delete `200`, segunda chamada `404`, card some; clear `200`, HTML sem cards |
| 21 | prévia `200 image/png`; segunda chamada em 0,014 s sem tocar o upstream (cache no R2) |
| 22 | objeto com `expires_at` forçado para o passado → cron `/cdn-cgi/local/scheduled` `200` → `GET /avatar/<id>` `404` e linha removida do R2; o objeto vivo continua `200` |
| 23 | `wrangler dev` parado e subido de novo, mesmo cookie: 2 cards e 2 GETs `200` (estado no KV/R2, não em memória) |
| 24 | 62 linhas de log no `wrangler dev`: zero `500`, zero exceção não tratada |
| 25 | screenshot 1365×768 em PT-BR, mesma estrutura do `baseline-vps/root.png` |
| 26 | botão Gerar → 3 cards, status "Avatares gerados.", `window.__errs` vazio |
| 27 | Excluir com confirm → 2 cards, status "Avatar excluído."; Limpar tudo coberto pelo item 20 do contrato |
| 28 | Baixar ZIP → `avatars.zip` 18.951 B, `unzip -t` ok, 3 PNGs |
| 29 | EN → `lang=en`, "RoboHash avatar generator", persiste após reload; voltar para PT funciona |
| 30 | 3 paradas de Tab até Gerar, Enter → `POST /generate` `200`; axe 4.10.2 → 2 violações `label-content-name-mismatch` nos botões PT/EN, **idênticas na VPS** (pré-existente; o item não passa em nenhuma das duas superfícies) |
| 31 | 320 px: `scrollWidth` 320, sem overflow horizontal |
| 33 | stream provado no teste nativo; ZIP de 100 MiB não executado |

Não executados: 6 (só assets locais), 32 (TTFB de fora), 34-35 (DNS e
rollback), 36 (o push não foi verificado: `gh` não está instalado e não há
token) e o ZIP de 100 MiB.
