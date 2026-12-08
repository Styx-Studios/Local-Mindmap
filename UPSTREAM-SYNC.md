# UPSTREAM-SYNC — Local Mindmap

O que neste repositório vem de fora, e o que este app faz de diferente da spec.

## De onde vem o comportamento

**Spec:** o **LocalMind** Electron/React/TypeScript, v0.5.9 — **somente leitura**. O app não existe
mais na máquina (nem em `C:\Dev\legado\Local\`) nem como repositório no GitHub: a spec ficou só no
histórico do git deste repositório. Nada de `storytold/*` é lido em build, teste ou release.

O que a porta copia é o comportamento e a geometria, não o código: o layout do `layout.ts` (mesmas
constantes), as regras da árvore do `store.ts`, o formato do `.tmind` do `persistence.ts`, o texto do
export e as armadilhas que os testes dele fixam. A suíte de testes dele (37 casos em
`layout.test.ts`/`export.test.ts`, mais os comportamentos do `store.ts` que ele **não** testava)
virou a suíte deste app em `crates/localmindmap-*`.

## Porta por fases (estado)

| Fase | Escopo | Estado |
|---|---|---|
| F1 (v0.1.0) | nascimento, modelo, layout, `.tmind` (abrir/salvar/salvar como), canvas com pan/zoom/fit/seleção, associação de arquivo, i18n, ícone | **concluída e publicada** (8 assets assinados) |
| F2 (v0.2.0) | edição: texto inline (guarda de IME), filho/irmão, excluir, colapsar, desfazer/refazer, indentar/desindentar/mover, menu de contexto, largura por arrasto, nota editável | **concluída e publicada** (16 testes de UI no kittest) |
| F3 (v0.3.0) | estilos por nó (cor/tinta, fonte, lado), 6 temas nomeados, minimapa, export Markdown/HTML/SVG/PNG | **concluída e publicada** |
| F4 (v0.4.0) | IA remota (BYOK via `local-ai`): conexões com chave no keychain, 5 ações, chat com streaming, cancelar/erros | **concluída e publicada** |
| F5 (v1.0.0) | paridade e polimento: tema claro craft, Ajuda ("Teclado e mouse"), tabela final, fixture de `.tmind` real, docs | **concluída e publicada** |
| F6 (v1.1.0) | **hot corners** (os "+" nos 4 lados da raiz, paridade), "Mover para…" com **lado** (diálogo, sem arrasto), robustez de IA (banner de erro visível, motivo do provider, timeouts, e2e localhost), preset OpenCode GO corrigido; **Ctrl+arrasto removido** (gesto instável no uso real) | **concluída e publicada** |
| F6.1 (v1.1.1) | o erro do provider usa o **motivo real** (`error.metadata.raw` + `provider_name`); o 429 de rate-limit da OpenRouter mostra "Google AI Studio: …" em vez de "Provider returned error"; **guardar antes de fechar** (Salvar/Não salvar/Cancelar quando o mapa está sujo) | **concluída e publicada** |
| F6.2 (v1.1.2) | **Gemini**: "Fetch models" usa a rota nativa `/v1beta/models` (o `/openai/models` é 404); **OpenCode Go**: a recipe validada do client (base `/inference/go/openai/v1`, `x-opencode-session` = UUID por request, `Content-Type` JSON), conexões antigas migradas da base Zen; auth/billing do Go/Zen documentado | **concluída e publicada** |

## Divergências declaradas (não são acidente)

- **IA sem motor local GGUF.** O app antigo carrega `.gguf` com `node-llama-cpp` (llama.cpp é C/C++).
  A suíte é Rust puro, sem dep C: a IA fala só com provedores remotos, pela crate `local-ai`
  (OpenAI-compatible: Gemini, OpenAI, Groq, OpenRouter, OpenCode, custom). Chave no keychain do SO,
  como nos outros apps. Caminho futuro, se fizer falta IA offline: um processo externo
  (`llama-server`) ou um binding puro — nenhum dos dois entra sem decisão explícita.
- **Anthropic** entra pelo preset OpenRouter, não por um adaptador nativo: a API da Anthropic não
  responde na rota `/chat/completions` que a suíte usa. Um adaptador próprio só se for pequeno.
- **Nota do nó é editável.** O app antigo tem o campo `note` e desenha o ponto, mas nenhuma forma de
  escrever nele (`setNote` nunca é chamado pela UI). Aqui a nota é editável — melhoria pedida, não
  paridade.
- **Re-parent pelo diálogo, não por arrasto.** O app antigo não tinha como mover um nó para outro
  pai a não ser desfazer e refazer a árvore. Aqui o menu do cartão e o menu **Edit** abrem
  "Mover para…", que escolhe o pai numa lista e, quando o pai é a raiz, a **direção** (Esquerda,
  Direita, Cima, Baixo) na mesma operação. O **Ctrl+arrasto** foi tentado na F5 e **removido na
  v1.1.0**: passava no kittest mas o gesto real não era confiável (um gesto que funciona 95% das
  vezes é pior que nenhum); fica registrado como melhoria futura. Os "+" da raiz (hot corners)
  criam um ramo já na direção certa, e o submenu "Side" muda a direção de um filho da raiz.
- **Guardar antes de fechar.** O app antigo fechava e perdia o que não estava salvo (só um aviso
  genérico do navegador, sem controle). Aqui, fechar com o mapa sujo **cancela o close** e abre um
  modal **Salvar / Não salvar / Cancelar** (o padrão do Word): Salvar grava — ou pede o caminho
  primeiro — e só fecha se a gravação der certo; Não salvar fecha; Cancelar mantém a janela. Um
  save-as cancelado não deixa um fechamento pendente. Acréscimo, não paridade.
- **Arrastar um arquivo para a janela** abre o mapa (o antigo só abria por diálogo/argv).
- **Temas:** o antigo tem 6 temas por variáveis CSS; aqui as **paletas são as mesmas** (`--bg`, `--panel`, `--accent`, `--canvas-dots`, `--minimap-*` viram os campos de `theme::Colors`) e mudam a janela inteira, o canvas e o minimapa. Além dos seis herdados, um **tema claro** no padrão craft (os cinzas neutros e o azul da suíte). Diferente do antigo: a escolha fica no `prefs.json` e no menu **View → Theme** (o antigo escondia nas Configurações).
- **Export:** Markdown, HTML, **SVG** e **PNG**. O SVG é acréscimo nosso (vetor, sem rasterizador). O PNG é renderizado pelo **mesmo desenho da tela** (contexto egui off-screen → malhas do epaint → preenchimento em software aqui, com o atlas de fonte), em 2× e comprimido com `miniz_oxide` (Rust puro, já no grafo via `zip`/`flate2`; compressão com nível 6, ~65 KB para um mapa típico). Não há lib de rasterização envolvida.
- **Minimapa** no canto inferior direito: o mapa inteiro, o retângulo do viewport e clique/arrasto que move a vista (o antigo tinha o mesmo, do ReactFlow).
- **IA remota com a chave do usuário**: conexões (preset de provedor + base URL + modelo + chave no keychain), **5 ações** (gerar mapa com profundidade/amplitude, expandir, expandir fundo, explicar, reescrever com instrução) e **chat** com streaming, "como nó"/"como ramo" e limpar. O cliente é o `local-ai` compartilhado (`chat_stream`/SSE), o parser é o extrator tolerante do app antigo (blocos de raciocínio, cercas, prosa, vírgula final). **Sem motor local GGUF** (llama.cpp é C/C++): limitação declarada.
- **Cancelar** para a exibição e descarta a resposta; não aborta o HTTP (o cliente compartilhado lê o stream até o fim) — limitação declarada, com o hook de aborto como follow-up na fonte.
- **Single-instance** não foi trazido: hoje cada arquivo aberto pela associação abre uma janela
  própria. O antigo reaproveitava a janela existente (`second-instance`); entra se incomodar.

## Paridade item a item (F5)

O LocalMind Electron como spec; onde a coluna "Aqui" diz **divergência**, a diferença é
deliberada e está detalhada na seção acima.

### Leiaute e canvas

| Antigo (Electron) | Aqui | Onde |
|---|---|---|
| leiaute nas 4 direções, balanceado, faixa por subárvore | igual | `crates/localmindmap-layout` (21 testes) |
| raiz = primeiro nó sem pai; raiz duplicada não trava | igual | layout + io |
| altura pelo texto; `width`/`fontSize` zero usam o padrão | igual | `node_size` |
| colapsar esconde a subárvore e mantém o lado | igual | `hidden_ids`/`resolve_sides` |
| `side` herdado pela subárvore; `up`/`down` só explícitos | igual | `compute_sides` |
| pan/zoom (roda/pinça no cursor)/"ajustar à janela"/seleção por clique | igual | `apps/localmindmap/src/canvas.rs` |
| minimapa com retângulo do viewport, clique e arrasto | igual | `canvas.rs` + `minimap_rect` |
| alça de largura no cartão (arrasto = um passo de desfazer) | igual | `canvas.rs` (`resizing`) |

### Edição da árvore

| Antigo (Electron) | Aqui | Onde |
|---|---|---|
| editar texto inline (duplo clique / F2), guarda de IME | igual | `edit.rs` + teste de IME |
| novo filho (Tab), novo irmão (Enter) | igual | `edit.rs` |
| excluir nó e subárvore (Delete), raiz protegida, seleciona o pai | igual | `edit.rs` + model |
| colapsar/expandir ramo (Espaço) | igual | `edit.rs` |
| desfazer/refazer (Ctrl+Z / Ctrl+Y) | igual | `model::History` |
| indentar/desindentar e reordenar (Alt+setas) | igual | `edit.rs` (`indent`/`outdent`/`moveUp`/`moveDown`) |
| menu do cartão: editar, filho, irmão, IA, colapsar, lado, fonte, largura, cor, excluir | igual | `edit.rs` (`card_menu`) |
| **hot corners: "+" nos 4 lados da raiz** | **paridade**: círculo tracejado no accent, clique cria o filho já naquela direção, seleciona e abre o texto; desenhados fora do `paint` (nunca no PNG) | `canvas.rs` (`corner_at`/`hot_corners`) |
| **mover nó para outro pai / outra direção** | **acréscimo**: diálogo "Mover para…" (pai + lado no root); o Ctrl+arrasto da F5 foi removido na v1.1.0 | `edit.rs` (`move_node_to`) |
| mover/redimensionar o próprio cartão | pan do canvas + alça de largura | canvas |

### Notas, estilo e temas

| Antigo (Electron) | Aqui | Onde |
|---|---|---|
| `color`, `fontSize`, `width`, `side` por nó | igual (menu do cartão/toolbar) | `edit.rs` + `doc.rs` |
| nota do nó (campo existe, **UI nunca escrevia**) | **divergência**: nota editável (menu → Nota…), ponto no cartão, incluída nos exports | `edit.rs` (`note_window`) |
| 6 temas por variáveis CSS | 6 paletas idênticas + **tema claro craft** (7), em View → Theme, salvos no `prefs.json` | `theme.rs` |

### Exportação

| Antigo (Electron) | Aqui | Onde |
|---|---|---|
| Markdown (títulos por nível, nota da raiz) | igual | `export.rs` |
| HTML (com as cores do tema) | igual | `export.rs` |
| PNG (canvas do ReactFlow → dataURL) | igual conceito: o **mesmo desenho da tela** via tesselação do epaint + rasterizador em software + `miniz_oxide`, em 2× | `png.rs` |
| — | **acréscimo**: SVG (vetor) | `export.rs` |

### IA

| Antigo (Electron) | Aqui | Onde |
|---|---|---|
| gerar mapa de um tema (profundidade/amplitude) | igual | `crates/localmindmap-ai` + `ai.rs` |
| expandir nó, expandir fundo, explicar | igual | idem |
| reescrever com instrução + 4 presets (curto, técnico, pergunta, corrigir) | igual | idem |
| chat com streaming, inserir como nó/ramo, copiar, limpar, parar | igual (parar = descarta a exibição; não aborta o HTTP — divergência declarada) | `ai.rs` |
| motor **local GGUF** (`node-llama-cpp`) | **divergência**: só remoto (llama.cpp é C/C++) | `libs/local-ai` |
| chave da API no cofre do SO por provedor, temperatura, modelo | igual (keychain do SO) | `ai.rs` + `local-ai` |

### Arquivos, janela e i18n

| Antigo (Electron) | Aqui | Onde |
|---|---|---|
| abrir/salvar/salvar como `.tmind` (pretty 2 espaços) | igual | `crates/localmindmap-io` |
| campos desconhecidos preservados no round-trip | igual | `MindNode::extra`/`MindMap::extra` |
| gravação atômica | igual | `localmindmap-io` |
| abrir por associação de arquivo e por argumento | igual | `main.rs` + `suite_entry.rs` |
| — | **acréscimo**: arrastar arquivo para a janela abre o mapa | `main.rs` |
| reusar a janela existente (`second-instance`) | **divergência**: cada arquivo abre a própria janela | — |
| pt/en/es (LocalePicker) | pt-br/es/ja (inglês é a fonte); segue o sistema, salvo | `i18n/` |
| About + verificação de atualização | igual (`craft-update`) + Ajuda "Teclado e mouse" | `app.rs` |

## Robustez da IA (v1.1.0)

O teste real (chave do usuário) expôs defeitos que o mock em processo não via:

- **O banner de erro era invisível**: o strip de status/erro era desenhado **depois** do canvas, que
  consome todo o espaço; o erro era setado e o usuário não via nada. Agora o strip é desenhado
  **antes** do canvas, com o motivo do provider e o botão Dismiss; o teste `ai-quota-error` fixa o
  caso "free usage reached" no render.
- **Erro do provider sem motivo**: o `ureq` tratava não-2xx como erro de transporte e descartava o
  corpo com o motivo ("invalid API key", "insufficient balance", "free usage limit"). O agente agora
  usa `http_status_as_error(false)` e lê o corpo; `provider_error` prefere `error.metadata.raw`
  (onde a OpenRouter põe a mensagem do provider upstream), prefixa com `metadata.provider_name` e só
  cai no `error.message` genérico quando não há raw. Um 429 de rate-limit aparece com o motivo e o
  provider, não com "Provider returned error".
- **Sem timeout**: o cliente não tinha deadline de leitura; um stream que não manda `[DONE]` e não
  fecha ficava pendurado. Agora há deadlines de DNS/conexão/envio/headers/corpo (10/10/30/60/120 s),
  e um stream que expira **depois** de já ter texto devolve o texto em vez de perdê-lo.
- **e2e permanente em localhost**: `crates/ai/tests/sse_e2e.rs` sobe um `TcpListener` que responde
  SSE OpenAI-shaped e cobre sucesso (texto → mapa), 401, 429, erro de quota dentro de 200 e o header
  `Authorization`. É o teste que o mock não era.
- **OpenCode Go (v1.1.2)**: a recipe validada (a extensão do usuário que usava Go com API key há um
  mês) é base `https://opencode.ai/inference/go/openai/v1`, `x-opencode-session` = **UUID aleatório
  por request** (`crypto.randomUUID()`), `Content-Type: application/json` e Bearer. Sem o session o
  gateway responde 400 `MissingSessionID` e a request cai no billing Models; a conexão antiga (base
  Zen) é migrada para a base Go no load. O Zen é `https://opencode.ai/zen/v1`, sem o header de Go e
  com os ids `…-free`.
- **Gemini (v1.1.2)**: o compat `/v1beta/openai/models` é **404**; o "Fetch models" usa a rota nativa
  `/v1beta/models` com `x-goog-api-key`, filtra `generateContent` e tira o prefixo `models/`.

**Auth e billing do OpenCode (fonte):** o client do opencode autentica no Console por **OAuth**
(`packages/core/src/plugin/provider/opencode.ts`, método "OpenCode Console account"); a alternativa
de key é rotulada **"API key (service account)"** (`opencode.ts:470`). Um service account **não tem
budget** e o Console recusa a key com 403 (`usage-limits.ts:105`); o Go Teams não cobre service
accounts (docs). O provider `opencode` do client usa `https://opencode.ai/inference/systemone/v1`
(`packages/ai/src/providers/opencode.ts:8`) — um protocolo próprio, não OpenAI-chat. **Conclusão:** o
plano Go/Zen é da **conta** (OAuth) ou de uma **key pessoal** do workspace Personal; key de
time/service-account (a do João, `org_…`) não carrega o plano e responde "Insufficient balance". O
`local-ai` não replica o OAuth (proprietário); para o app, use uma key **pessoal** do Go ou outro
provider (OpenRouter/Groq/Gemini/etc.).

O `local-ai` mudou (timeouts, `provider_error`, `chat_stream_with_key` aditivo, preset Go); os
espelhos dos irmãos (office/pdf/obsidian) precisam do mesmo sync antes de reler a fonte.

## Forks vendored (`libs/`)

| Árvore | Origem | Revisão | Sync |
|---|---|---|---|
| `libs/egui` | storytold/egui (fork do egui) | `079906a4e03f06680c1e971808416a25827c6685` | skill `sync-upstream`; patches da suíte (bidi, scripting, viewport hooks) |
| `libs/winit` | storytold/winit (fork do winit) | `3fd7ae64762f82a73b78bd24f453f82c4291067d` | idem |
| `libs/craft-libs` | storytold/craft-libs | base `1e6f1278` | idem, **exceto** `crates/update` (abaixo) |
| `libs/craft-libs/crates/update` | **`Styx-Studios/local-libs`** | `HASHES.update` da fonte | **fora do sync-upstream**: fork permanente consciente. Mudança vai na fonte e replica com `scripts/sync.ps1 -Mode push`; a cópia aqui é espelho e nunca se edita in place |
| `libs/craft-libs/crates/platform`, `libs/craft-libs/crates/i18n`, `libs/craft-libs/crates/window` | **`Styx-Studios/local-libs`** (ours since 2026-12-04) | `HASHES.platform`, `HASHES.i18n`, `HASHES.window` of the source | **out of `sync-upstream`**, like `update`: change them in the source and replicate with `scripts/sync.ps1 -Crate <crate> -Mode push`; `scripts/check-mirror.sh` fails on an edited copy |
| `libs/winprint.rs` | alampy/winprint.rs (BSD-3) | `417ac3c` | usado por `craft-libs/crates/print` |
| `libs/rustls-rustcrypto` | fork da suíte | — | the updater pins it; the code is a mirror of `vendor/rustls-rustcrypto` in `Styx-Studios/local-libs` (`scripts/vendor.ps1 -Lib rustls-rustcrypto`), patches in its `PATCHES.md` |
| `assets/craft-fonts` | storytold/craft-fonts | `b076417b5880bd4154bd22f00695b1d28c6bea83` | build input (`CRAFT_FONTS_DIR`) |

O app nasceu do molde `Styx-Studios/local-app-template` (`nascer-app.ps1`): o script foi usado uma vez e
**removido** do repo, como manda o README do molde.
