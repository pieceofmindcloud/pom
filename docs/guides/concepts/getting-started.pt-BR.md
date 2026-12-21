---
id: getting-started
label: Primeiros passos
summary: Da primeira máquina a uma rede com duas
title: Primeiros passos
order: 20
---

:::lead
Uma rede começa com uma máquina administradora. As outras entram por convite. Nenhum modelo é passado na linha de comando: tudo depois do primeiro arranque acontece por esta interface.
:::

:::diagram setup
O administrador cria a rede e gera o convite. A máquina nova acha o administrador pela descoberta local, ou recebe o convite colado, e passa de entrando para conectada.
:::

:::steps
### Inicie o binário
Rode o executável pom sem argumentos. Sem arquivo de configuração, o nó cria uma rede própria e vai direto para a interface.
### Abra a interface
Acesse http://<máquina>:8080/. A interface e a API sempre ficam na porta do gateway, que é 8080 por padrão.
### Dê um nome à máquina
A primeira execução pede um nome, dado à máquina e à rede dela. Esta máquina é a administradora principal dessa rede: a rede é a chave dela, o arquivo `.pom-node.key`. Perder essa máquina é perder a rede, então faça um backup em Minha máquina. Para trazer a rede de volta numa máquina nova, escolha **Restaurar de um backup** nesta primeira tela em vez de dar um nome, com o arquivo e a frase secreta: a máquina reinicia como a do backup e os membros a encontram de novo. Apague ou desligue a máquina antiga antes.
### Deixe a rede ser encontrada
Em Redes, a configuração rápida diz quem vê a rede (privada, listada nesta rede local, ou pública) e quem pode entrar. Uma rede privada é encontrada pelo cartão dela: **Compartilhar** na sua própria linha baixa o cartão.
### Junte a segunda máquina
Na outra máquina, rode o mesmo binário e abra Redes. Ache a rede na rede local, no diretório público, ou com **Adicionar rede** e o cartão, e então **Pedir para entrar** com um papel. O administrador aprova o pedido, e a máquina entra com a chave que recebe.
:::

:::note O administrador vê quem pede
Cada pedido aparece no sino do administrador com o nome da máquina, o papel, a conexão e o hardware, e é decidido na conversa do lobby.
:::

:::warn Troque a senha padrão
Depois da configuração, a senha do painel é admin e a interface mostra um aviso fixo até você trocá-la em Preferências. Pastas, reservas de memória e limite térmico vêm de padrões da máquina e também podem ser ajustados depois.
:::

Com as duas máquinas na rede, o próximo passo é ter um modelo: traga um GGUF para a pasta de modelos ou use Procurar Modelos (o plugin do Hugging Face, instalado em Plugins), e siga o guia Do modelo ao cluster servindo.

:::note Máquinas em redes diferentes
Fora da mesma rede local, a descoberta automática não alcança o administrador. Inicie o nó com --bootstrap <administrador>:42777 e veja o guia Rede local e internet.
:::

:::checklist Pronto para o próximo passo quando
- As duas máquinas aparecem no Painel.
- A senha padrão do painel foi trocada em Preferências.
- Há um modelo GGUF na pasta de modelos, ou um download concluído em Downloads.
:::

:::faq
### Preciso abrir portas no roteador?
Na mesma rede local, não: a descoberta por UDP basta. Entre redes diferentes, veja o guia Rede local e internet, que lista as portas e o endereço anunciado.
### Posso rodar dois nós na mesma máquina?
Sim, desde que cada um tenha o próprio diretório de trabalho (POM_HOME) e portas próprias, por exemplo --port 42778 --gateway-port 8091 no segundo.
### Perdi o convite. E agora?
No administrador, Minha Rede > Chaves de conexão mostra de novo a chave de conexão; Redes > Compartilhar baixa o cartão da rede.
:::

:::deep docs/subsystems/operations.md
Subida de um cluster de duas máquinas e verificação
:::

:::deep docs/subsystems/web-ui.md
O assistente de primeiro acesso na interface
:::
