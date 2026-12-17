---
id: screen-plugins
label: Plugins
summary: Instale, ative, atualize e compile os plugins desta máquina
title: Plugins
route: /plugins
order: 130
---

:::lead
Plugins é a loja desta máquina: cada plugin do catálogo, gratuito ou pago, com o estado dele aqui - instalado, licenciado, atualizado - e as ações para instalar, ativar, atualizar ou remover. Cada plugin é independente e roda num processo próprio ao lado do nó.
:::

![Plugins: um cartão por plugin com os selos, as telas, a versão e as plataformas, e à direita o cartão para adicionar um plugin do GitHub.](../images/pt-BR/plugins.webp)

## Um cartão de plugin

:::cards
### Selos
**Licença ativa** ou **Não exige licença**, **Destaque** e **Equipe PoM** para plugins publicados pela equipe do PoM, e de onde ele veio: GitHub, ou um **Build local**.

Um plugin instalado também mostra se roda isolado: **Sem sandbox** para um plugin que não declara sandbox e roda como qualquer programa da máquina, como os plugins sempre rodaram; **Sandbox declarado** para um que declara o que precisa (rede, GPU, pastas), mas que esta versão do POM ainda não isola; **Sandbox** quando o POM o roda no próprio sandbox (no Linux, no macOS e no Windows; no Windows a primeira abertura de cada plugin com sandbox pede sua permissão, pelo aviso de administrador do Windows, para ele continuar falando com o POM nesta máquina). Um plugin com sandbox não mexe em outros processos nem alcança os arquivos do node e as pastas dos outros plugins; onde a máquina permite, nem vê os outros processos. A rede dele ainda não é isolada. Aponte para o selo para ver o que o plugin pede. Antes de instalar do GitHub um plugin que declara sandbox, o diálogo lista o que ele pede, e uma atualização que pede mais que a versão instalada (ou que sai do sandbox) aparece em âmbar, no diálogo e na lista de atualizações.
### Versão e plataformas
A versão instalada (ou a mais nova que esta máquina pode instalar) e os sistemas que o plugin suporta. Uma versão feita para outro sistema nunca é oferecida.
### Ativações
Para um plugin licenciado, quantas ativações da licença estão em uso e quando a licença vence.
### Ações
**Atualizar**, **Desativar**, **Desinstalar plugin**, ou **Instalar** para um ainda não instalado. Um plugin com configurações tem uma engrenagem que as abre.
:::

## Conseguindo um plugin

:::steps
### Da loja
Plugins gratuitos instalam com um clique. Um plugin pago abre a página de compra no seu navegador; a chave de licença que ela te dá é colada no formulário de licença daqui e ativa todos os plugins que aquela chave concede. Um plugin marcado **Em breve** já foi anunciado mas ainda não tem versão publicada: ele aparece na lista sem nada para comprar ou instalar.
### Do GitHub
**Adicionar do GitHub** recebe o endereço de um repositório público e instala a versão mais nova compatível com esta máquina. Um plugin de fora da equipe do PoM pede uma confirmação antes: o código dele não foi revisado.
### Mantendo em dia
**Verificar atualizações** consulta todos os plugins instalados e o próprio PoM de uma vez, e lista o que há de mais novo. O PoM é instalado por último, porque reinicia o nó.
### O cluster
Instalar e os outros botões do card agem nesta máquina. Num admin, quando há workers que delegaram o gerenciamento, cada card ganha também **Cluster** e uma linha dizendo em quantas máquinas o plugin está instalado. Cluster abre uma janela com a versão em cada máquina e o passo que ela pode dar - instalar, atualizar para a versão mais nova para aquela máquina, ou ativar a licença - e desinstalar, uma máquina por vez ou várias marcadas de uma vez. Workers que não delegaram aparecem esmaecidos: o operador deles gerencia os plugins.
:::

:::note Desenvolva seu plugin
A segunda aba aponta para o plugin de exemplo e para a página onde um plugin é enviado à loja. Numa máquina em modo de desenvolvimento, um plugin com o código-fonte montado também ganha **Recompilar e reinstalar**; uma compilação local não concede nenhum recurso licenciado.
:::

:::diagram plugins
Cada plugin roda num processo próprio ao lado do nó. A licença ou o repositório GitHub vale só para esta máquina.
:::

:::deep docs/subsystems/enterprise-licensing.md
Licenças, o host de processos e as atualizações
:::

:::deep docs/subsystems/plugins-ui.md
Como um plugin adiciona menus e telas
:::
