use windows::core::{w, BOOL};
use windows::Win32::Graphics::DirectWrite::*;

pub(super) struct FontFamily {
    pub name: String,
    pub label: String,
    search_key: String,
}

impl FontFamily {
    pub fn matches(&self, query: &str) -> bool {
        self.search_key.contains(query)
    }
}

fn localized(names: &IDWriteLocalizedStrings, locale: windows::core::PCWSTR) -> Option<String> {
    unsafe {
        let mut index = 0;
        let mut found = BOOL::default();
        names.FindLocaleName(locale, &mut index, &mut found).ok()?;
        if !found.as_bool() {
            return None;
        }
        name_at(names, index)
    }
}

fn name_at(names: &IDWriteLocalizedStrings, index: u32) -> Option<String> {
    unsafe {
        let len = names.GetStringLength(index).ok()? as usize;
        let mut value = vec![0; len + 1];
        names.GetString(index, &mut value).ok()?;
        Some(String::from_utf16_lossy(&value[..len]))
    }
}

pub(super) fn installed_families() -> windows::core::Result<Vec<FontFamily>> {
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut collection = None;
        factory.GetSystemFontCollection(&mut collection, true)?;
        let collection = collection.ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
        })?;
        let mut families = (0..collection.GetFontFamilyCount())
            .filter_map(|index| {
                let names = collection
                    .GetFontFamily(index)
                    .ok()?
                    .GetFamilyNames()
                    .ok()?;
                let name = localized(&names, w!("en-US")).or_else(|| name_at(&names, 0))?;
                let label = localized(&names, w!("zh-CN")).unwrap_or_else(|| name.clone());
                let search_key = format!("{name} {label}").to_lowercase();
                Some(FontFamily {
                    name,
                    label,
                    search_key,
                })
            })
            .collect::<Vec<_>>();
        families.sort_by_key(|family| family.name.to_lowercase());
        Ok(families)
    }
}
