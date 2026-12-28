//! Fontes e desenho de texto (DirectWrite).

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_CLIP, ID2D1DeviceContext, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{PCWSTR, w};

pub struct Fonts {
    pub title: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub clock: IDWriteTextFormat,
    pub icon: IDWriteTextFormat,
    pub icon_big: IDWriteTextFormat,
    /// Letra da música: semibold, centralizada.
    pub lyric: IDWriteTextFormat,
    /// Próxima linha da letra (menor).
    pub lyric_next: IDWriteTextFormat,
    /// Texto de botão (centralizado).
    pub button: IDWriteTextFormat,
    /// Título alinhado à direita (porcentagens).
    pub title_right: IDWriteTextFormat,
    /// Ícone pequeno (raio dentro da bateria).
    pub small_icon: IDWriteTextFormat,
    /// Texto pequeno centralizado e alinhado à direita (fileira de controles do player).
    pub small_center: IDWriteTextFormat,
    pub small_right: IDWriteTextFormat,
    /// O "10" miudinho dos botões de voltar/avançar 10 s.
    pub tiny_center: IDWriteTextFormat,
    /// Texto normal alinhado à direita (relógio da barra).
    pub body_right: IDWriteTextFormat,
    /// Texto normal centralizado (calendário).
    pub body_center: IDWriteTextFormat,
    /// Número grande (Pomodoro, temperatura).
    pub big: IDWriteTextFormat,
}

pub(crate) fn format(
    f: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
    align: DWRITE_TEXT_ALIGNMENT,
) -> windows_core::Result<IDWriteTextFormat> {
    // O idioma da fonte escolhe a forma certa dos ideogramas (japonês × chinês).
    let locale: Vec<u16> = vitral_core::i18n::current().code().encode_utf16().chain(Some(0)).collect();
    unsafe {
        let tf = f.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            PCWSTR(locale.as_ptr()),
        )?;
        tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        tf.SetTextAlignment(align)?;
        tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let sign = f.CreateEllipsisTrimmingSign(&tf)?;
        let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        tf.SetTrimming(&trimming, &sign)?;
        Ok(tf)
    }
}

impl Fonts {
    pub fn new(f: &IDWriteFactory, scale: f32) -> windows_core::Result<Self> {
        SWAPS.get_or_init(|| find_swaps(f));
        let ui = w!("Segoe UI");
        let icons = w!("Segoe MDL2 Assets");
        let l = DWRITE_TEXT_ALIGNMENT_LEADING;
        let c = DWRITE_TEXT_ALIGNMENT_CENTER;
        Ok(Self {
            title: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0 * scale, l)?,
            body: format(f, ui, DWRITE_FONT_WEIGHT_NORMAL, 12.5 * scale, l)?,
            small: format(f, ui, DWRITE_FONT_WEIGHT_NORMAL, 11.0 * scale, l)?,
            clock: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_LIGHT, 28.0 * scale, l)?,
            icon: format(f, icons, DWRITE_FONT_WEIGHT_NORMAL, 14.0 * scale, c)?,
            icon_big: format(f, icons, DWRITE_FONT_WEIGHT_NORMAL, 18.0 * scale, c)?,
            lyric: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0 * scale, c)?,
            lyric_next: format(f, ui, DWRITE_FONT_WEIGHT_NORMAL, 13.0 * scale, c)?,
            button: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.5 * scale, c)?,
            title_right: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0 * scale, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
            small_icon: format(f, icons, DWRITE_FONT_WEIGHT_NORMAL, 9.0 * scale, c)?,
            small_center: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.0 * scale, c)?,
            small_right: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.0 * scale, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
            tiny_center: format(f, ui, DWRITE_FONT_WEIGHT_BOLD, 7.5 * scale, c)?,
            body_right: format(f, ui, DWRITE_FONT_WEIGHT_NORMAL, 12.5 * scale, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
            body_center: format(f, ui, DWRITE_FONT_WEIGHT_NORMAL, 12.5 * scale, c)?,
            big: format(f, ui, DWRITE_FONT_WEIGHT_SEMI_LIGHT, 40.0 * scale, c)?,
        })
    }
}

/// Ícones que a fonte de ícones do LiberNT não tem, cada um com um parecido que ela tem.
const SIMILAR: [(u16, u16); 27] = [
    (0xE705, 0xEA18), // VPN: escudo
    (0xE70B, 0xE77C), // nota rápida: bloco
    (0xE765, 0xE75F), // teclado: teclas
    (0xE76F, 0xE784), // separador deitado: em pé
    (0xE775, 0xE713), // personalizar: engrenagem
    (0xE777, 0xE72C), // reiniciar: atualizar
    (0xE7C4, 0xE8F9), // visão geral: trocar de app
    (0xE7F8, 0xE977), // notebook: computador
    (0xE81E, 0xE89A), // camadas: páginas
    (0xE82F, 0xEA80), // lâmpada
    (0xE83D, 0xEA18), // firewall: escudo
    (0xE841, 0xE842), // fixado
    (0xE88A, 0xE701), // ponto de acesso: Wi-Fi
    (0xE8B2, 0xE714), // filmes: vídeo
    (0xE916, 0xE917), // cronômetro: relógio
    (0xE945, 0xE7E8), // raio: energia
    (0xE992, 0xE767), // volume, do mais baixo ao mais alto
    (0xE993, 0xE767),
    (0xE994, 0xE767),
    (0xE995, 0xE767),
    (0xE9D5, 0xEA37), // tarefas: lista
    (0xE9E9, 0xE90F), // controles: ferramenta
    (0xEC05, 0xE908), // rede do celular: barras de sinal
    (0xEC48, 0xE8BE), // economia: folha
    (0xEC4A, 0xE9D9), // desempenho: diagnóstico
    (0xEC50, 0xE8B7), // Explorador: pasta
    (0xECAA, 0xED35), // app sem ícone: apps
];

/// As trocas de [`SIMILAR`] que este sistema precisa. No Windows, nenhuma.
static SWAPS: std::sync::OnceLock<Vec<(u16, u16)>> = std::sync::OnceLock::new();

fn find_swaps(f: &IDWriteFactory) -> Vec<(u16, u16)> {
    let font = || -> windows_core::Result<Option<IDWriteFont>> {
        unsafe {
            let mut coll = None;
            f.GetSystemFontCollection(&mut coll, false)?;
            let Some(coll) = coll else { return Ok(None) };
            let (mut idx, mut exists) = (0u32, windows_core::BOOL(0));
            coll.FindFamilyName(w!("Segoe MDL2 Assets"), &mut idx, &mut exists)?;
            if !exists.as_bool() {
                return Ok(None);
            }
            coll.GetFontFamily(idx)?.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).map(Some)
        }
    };
    let Ok(Some(font)) = font() else { return Vec::new() };
    let has = |c: u16| unsafe { font.HasCharacter(c as u32) }.is_ok_and(|b| b.as_bool());
    let list: Vec<(u16, u16)> = SIMILAR.into_iter().filter(|(from, to)| !has(*from) && has(*to)).collect();
    if !list.is_empty() {
        log::info!("ícones: {} trocados por parecidos (a fonte deste sistema não tem)", list.len());
    }
    list
}

/// UTF-16 pronto para desenhar. Um ícone sozinho que falta na fonte vira um parecido.
pub fn utf16(text: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if let [c] = wide[..]
        && let Some((_, to)) = SWAPS.get().and_then(|l| l.iter().find(|(from, _)| *from == c))
    {
        wide[0] = *to;
    }
    wide
}

/// Desenha `text` dentro de `rect` (corta com reticências se não couber).
pub fn draw(
    d2d: &ID2D1DeviceContext,
    fmt: &IDWriteTextFormat,
    brush: &ID2D1SolidColorBrush,
    text: &str,
    rect: D2D_RECT_F,
) {
    let text = vitral_core::i18n::tr(text);
    let wide = utf16(&text);
    unsafe {
        d2d.DrawText(&wide, fmt, &rect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
}

/// Texto traduzido pronto para menus e janelas do Windows.
pub fn tw(text: &str) -> windows_core::HSTRING {
    windows_core::HSTRING::from(&*vitral_core::i18n::tr(text))
}

/// Traduz um texto com "{}" e coloca o nome no lugar (nomes de apps, arquivos, teclas).
pub fn trf(template: &str, value: &str) -> String {
    vitral_core::i18n::tr(template).replacen("{}", value, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icone_que_falta_vira_um_parecido() {
        let _ = SWAPS.set(vec![(0xE765, 0xE75F)]);
        assert_eq!(utf16("\u{E765}"), [0xE75F]);
        assert_eq!(utf16("\u{E710}"), [0xE710]);
        // Só o ícone sozinho; texto comum fica como está.
        assert_eq!(utf16("a\u{E765}"), [0x61, 0xE765]);
    }

    #[test]
    fn parecidos_nao_se_repetem_nem_apontam_para_outro_que_falta() {
        for (i, (from, to)) in SIMILAR.iter().enumerate() {
            assert!(SIMILAR.iter().skip(i + 1).all(|(f, _)| f != from));
            assert!(SIMILAR.iter().all(|(f, _)| f != to));
        }
    }
}

/// Glifos da fonte Segoe MDL2 Assets (vem com o Windows 10 e 11).
pub mod glyph {
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PREV: &str = "\u{E892}";
    pub const NEXT: &str = "\u{E893}";
    pub const VOLUME: &str = "\u{E767}";
    pub const MUTE: &str = "\u{E74F}";
    pub const CAMERA: &str = "\u{E722}";
    pub const MIC: &str = "\u{E720}";
    pub const MIC_OFF: &str = "\u{EC54}";
    pub const HEADPHONE: &str = "\u{E7F6}";
    pub const ROBOT: &str = "\u{E99A}";
    pub const CHECK: &str = "\u{E73E}";
    pub const MUSIC: &str = "\u{E8D6}";
    pub const BRIGHTNESS: &str = "\u{E706}";
    pub const TIMER: &str = "\u{E916}";
    pub const BOLT: &str = "\u{E945}";
    pub const WIFI: &str = "\u{E701}";
    pub const ETHERNET: &str = "\u{E839}";
    pub const CELL: &str = "\u{EC05}";
    pub const PHONE: &str = "\u{E8EA}";
    pub const BLUETOOTH: &str = "\u{E702}";
    pub const VOL0: &str = "\u{E992}";
    pub const VOL1: &str = "\u{E993}";
    pub const VOL2: &str = "\u{E994}";
    pub const VOL3: &str = "\u{E995}";
    pub const LEFT: &str = "\u{E76B}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const BELL: &str = "\u{EA8F}";
    pub const REPEAT: &str = "\u{E8EE}";
    pub const TASKS: &str = "\u{E9D5}";
    pub const ADD: &str = "\u{E710}";
    pub const CLOSE: &str = "\u{E711}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const BACK: &str = "\u{E72B}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const COPY: &str = "\u{E8C8}";
    pub const INSTALL: &str = "\u{E7B8}";
    pub const STOPWATCH: &str = "\u{E916}";
    pub const CALENDAR: &str = "\u{E787}";
    pub const PIN: &str = "\u{E718}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const USB: &str = "\u{E88E}";
    pub const CONVERT: &str = "\u{E8AB}";
    pub const PICTURE: &str = "\u{E91B}";
}
