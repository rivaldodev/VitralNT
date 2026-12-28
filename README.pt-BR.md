<div align="center">

<img src="packaging/icone/vitralnt-512.png" width="112" alt="Ícone do VitralNT">

# VitralNT

Dock, barra superior e ilha dinâmica de vidro para o [LiberNT](https://libernt.com).

[English](README.md) · **Português**

</div>

## Créditos

O VitralNT é uma adaptação do **[Vitral](https://github.com/Wawrzenieck/Vitral)**, criado por **Thiago Oliveira** ([@Wawrzenieck](https://github.com/Wawrzenieck)).
O desenho e as funções são do Vitral. Aqui o programa só é adaptado ao LiberNT, com a [autorização do autor](https://github.com/Wawrzenieck/Vitral/issues/1).

Para Windows 10 e 11, use o Vitral original. Esta versão não é feita nem mantida pelo autor do Vitral: problemas com o VitralNT não devem ser enviados a ele.

## Estado

Em adaptação. Funciona no LiberNT dentro de uma máquina virtual (QEMU, 27/12/2026). Ainda não foi testado em um computador de verdade.

Testado: instalador, dock, barra superior, ilha, lista de apps, busca, abrir programas, Alt+Tab, Configurações e a volta da barra do LiberNT com Ctrl+Alt+Shift+F12.

Limites conhecidos no LiberNT:

- Não há aviso quando a internet cai ou volta.
- As janelas de terminal aparecem no dock como "conhost", sem ícone.
- Alguns ícones que a fonte do LiberNT não tem são trocados por parecidos.
- Na máquina virtual, sem placa de vídeo, há pequenos engasgos.

## O que muda em relação ao Vitral

Base: Vitral 0.10.0, commit [`9607524`](https://github.com/Wawrzenieck/Vitral/commit/9607524c9556d0f659b5f8d664a5cb92e6564cdd). Mudanças feitas a partir de 27/12/2026:

- Nome e ícone próprios, como o autor pediu.
- Arquivos, janelas, chaves do Registro e pasta de configurações com nomes próprios. Os dois programas não se misturam.
- Sem aviso de versão nova. No lugar dele, as Configurações têm um crédito com o link do projeto original.
- Sem os pacotes MSIX e winget do Vitral.
- Ajustes para o LiberNT: início sem as funções de rede que faltam nele, lista de apps lida do menu Iniciar, abertura de atalhos, medida de memória e ícones.

O histórico do git guarda todas as mudanças. As do Vitral vêm antes das nossas.

## Compilar

Precisa do Rust estável e do Visual Studio Build Tools, com C++ e o Windows SDK.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\montar-instalador.ps1
```

## Licença

Copyright © 2026 Thiago Oliveira (Vitral). Copyright © 2026 dos autores do VitralNT, nas mudanças.

Programa livre, sob a [GNU GPL, versão 3](LICENSE), a mesma do Vitral. Sem garantia.
