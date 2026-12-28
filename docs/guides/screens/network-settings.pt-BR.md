---
id: screen-network-settings
label: Informações da rede
summary: Quem vê a sua rede, quem pode entrar, como as máquinas se conectam e onde ela fica
title: Informações da rede
route: /config/network
order: 220
---

:::lead
Esta tela é o retrato da rede em que esta máquina está: quem a vê, o que ela diz a eles, quem pode entrar e em que papel, como as máquinas se conectam, e onde ela fica. Um administrador autorizado edita; os demais leem.
:::

![Informações da rede: quem pode ver a rede, com a janela de pareamento abaixo das duas escolhas, e o nome público e a organização dela.](../images/pt-BR/network-settings.webp)

:::steps
### Quem vê esta rede
**Privada** não aparece em lugar nenhum: uma máquina nova a encontra pelo cartão dela, que **Compartilhar** na tela Redes baixa. Serve para uma equipe, uma casa, o cluster de uma empresa ou uma máquina sozinha, e é como uma instalação nova começa. **Pública** é listada na rede local e no diretório público, onde qualquer máquina POM a encontra. Abaixo das duas escolhas, **Janela de pareamento** - **Mostrar nesta rede local por N minutos** - lista uma rede privada na tela Redes de toda máquina da mesma rede local até a janela fechar sozinha, tempo para trazer uma máquina: ela fala direto com os administradores da rede, sem nada ir para a internet. Fora de uma janela, ninguém na rede local vê uma rede privada. Ao contrário do resto da tela, **Mostrar** e **Fechar agora** valem na hora, sem Salvar; uma rede que acabou de virar Privada abre a janela depois que essa mudança for salva. Numa rede pública fica apagada, porque uma rede pública fica listada na rede local o tempo todo. Quando esta máquina não tem endereço na rede local, uma linha âmbar abaixo da janela avisa, porque uma janela então não listaria nada que alguém alcance (Minha máquina explica por quê).
### Conte sobre a sua rede
O nome público, a organização, a descrição e as regras são o que os outros leem antes de pedir para entrar. Descrição e regras aceitam Markdown.
### Quem pode entrar
**Fechada**: ninguém novo, e os membros atuais continuam funcionando. **Perguntar a um administrador**: cada pedido espera um administrador aprovar. **Automática**: todo pedido para um papel aceito é aprovado ao chegar, sem um administrador olhar - para uma rede privada numa rede local confiável. Depois, quais papéis são aceitos: worker, visitante, administrador. Desmarcar todos os papéis anuncia a rede como fechada.
### Como as máquinas se conectam
O direto é sempre tentado primeiro; isto diz o que vem depois. **Só direto** usa a rede local, uma VPN, um endereço público ou uma porta aberta, e nenhum terceiro vê o tráfego, mas uma máquina atrás de NAT não entra de fora. **Os relays desta rede** (o padrão) deixa só os administradores, os relays dedicados e, se você permitir, os workers fazerem relay. **Qualquer relay** inclui os relays públicos, para máquinas atrás de NATs difíceis. Um relay não lê o tráfego, mas vê quais máquinas falam, quando e quanto.
### Onde ela fica
Numa rede pública, a localização num mapa, que o diretório usa para a distância entre redes.
:::

:::note Salvar
Assim que algo muda, o **Salvar detalhes da rede** aparece no rodapé da tela e fica lá enquanto você rola, com **Descartar alterações** ao lado; ele sai quando a mudança é salva ou descartada. A medição de trabalho de GPU salva do mesmo jeito. Ir para outra tela antes de salvar pergunta antes: **Ficar** mantém você na tela para salvar, **Sair sem salvar** descarta as alterações.
:::

:::cards
### Relé
Quando a internet alcança um administrador, ele faz relé para os membros da própria rede por padrão (um worker só quando o principal deixa os workers fazerem relé); fazer relé para todos é uma opção aqui, aberta só a um administrador de uma rede pública. Como as outras perguntas desta tela, as escolhas de relé e de diretório abaixo só valem quando você aperta Salvar.
### Diretório público
Abaixo do relé, "Ajudar outras máquinas a encontrar redes públicas" decide se esta máquina guarda a lista assinada de redes públicas e responde às máquinas que procuram uma. Um host também repassa registros pkarr à DHT para as máquinas que a DHT não atende. É uma chave só, ligada por padrão: esta máquina hospeda enquanto for administradora de uma rede pública que a internet alcança, e começa ou para sozinha conforme isso muda. Abaixo da chave, três caixas decidem o que um host serve, cada uma por si: os registros de redes públicas, a lista dos outros hosts do diretório que ele conhece e o relé pkarr. Enquanto a máquina não pode hospedar, as caixas ficam apagadas e uma linha âmbar diz por quê (não é administradora de uma rede pública, ou a internet não a alcança). Uma máquina que serve os registros ou a lista se anuncia na DHT para que máquinas novas a encontrem. Uma máquina que não hospeda, seja desligada, esperando essas condições ou com as três caixas desmarcadas, não serve nada para outras redes: responde só com o registro da própria rede. Uma caixa desmarcada para aquela parte da mesma forma.
### Travessia de NAT
O painel diz, para duas máquinas que não se enxergam, em qual dos três passos falha: o relatório de NAT, os relés ou o hole punch.
### Máquinas admitidas
As admissões aprovadas, cada uma com **Revogar** atrás de uma confirmação.
### Medição de trabalho de GPU
O principal liga ou desliga a medição aqui, a qualquer momento: o ciclo de pagamento, a tolerância antes de um ciclo fechar, amostras e desafios por máquina, a penalidade, o verificador e se os estágios do Strata são reexecutados. Toda máquina acompanha em segundos. O livro em si é o plugin de medição em um admin; o painel avisa quando esta máquina não o roda.
:::

:::note Salvar propaga
Uma mudança é escrita neste nó, assinada, enviada a cada peer e publicada no diretório.
:::

:::deep docs/subsystems/p2p-network.md
Listagem, relés e travessia de NAT
:::

:::deep docs/subsystems/security-model.md
Quem pode mudar o quê numa rede
:::
