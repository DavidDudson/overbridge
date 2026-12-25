use ob_gui_api::metrics::size;

/// At most.
const TOP_SHARE: f32 = 0.45;

/// Logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    pub(crate) sidebar: f32,
    pub(crate) top: f32,
    pub(crate) diff: Option<f32>,
}

const DIFF_FILES: f32 = 372.0;

pub(crate) fn diff_files(width: f32) -> f32 {
    DIFF_FILES.min(width * 0.35)
}

/// The configured list width and top pane height are upper limits.
pub(crate) fn layout(
    width: f32,
    height: f32,
    list_width: u16,
    top_height: u16,
    collapsed: bool,
) -> Layout {
    let narrow = width <= f32::from(size::NARROW);
    let sidebar = if collapsed {
        f32::from(size::RAIL)
    } else if narrow {
        f32::from(list_width.min(size::SIDEBAR_NARROW))
    } else {
        f32::from(list_width)
    };

    Layout {
        sidebar,
        top: f32::from(top_height).min(height * TOP_SHARE),
        diff: (!narrow).then(|| f32::from(size::DIFF_PANEL).min((width - sidebar) / 2.0)),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_columns_follow_the_window() {
        let cases = [
            ((1280.0, 720.0, 360, 300), (360.0, 300.0, Some(432.0))),
            ((1101.0, 800.0, 360, 300), (360.0, 300.0, Some(370.5))),
            ((1100.0, 800.0, 360, 300), (272.0, 300.0, None)),
            ((800.0, 500.0, 360, 300), (272.0, 225.0, None)),
            ((900.0, 800.0, 240, 200), (240.0, 200.0, None)),
        ];
        for ((width, height, list, top), (sidebar, height_of_top, diff)) in cases {
            let expected = Layout {
                sidebar,
                top: height_of_top,
                diff,
            };
            assert_eq!(
                layout(width, height, list, top, false),
                expected,
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn a_collapsed_list_takes_the_rail_width() {
        let sidebar = layout(1280.0, 800.0, 360, 300, true).sidebar;
        assert!((sidebar - 52.0).abs() < f32::EPSILON, "{sidebar}");
    }
}
