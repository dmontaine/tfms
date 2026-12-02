// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The VM's view of the real `catalog` crate: a file's keyspace and its fields' stored types by position.

use crate::value::*;

impl CatalogView for catalog::Catalog {
    fn names(&self) -> Vec<String> {
        self.state().files.values().map(|m| m.row.name.clone()).collect()
    }

    fn file(&self, name: &str) -> Option<FileInfo> {
        let st = self.state();
        let m = st.file(name).ok().flatten()?;
        let mut fields: Vec<FieldInfo> = Vec::new();
        let mut shapes: Vec<FieldShape> = Vec::new();
        if let Some(def) = &m.def {
            let max = def.fields.iter().map(|f| f.pos as usize).max().unwrap_or(0);
            fields = (1..=max).map(|p| FieldInfo { name: format!("F{}", p), ty: FieldType::Text, checked: false }).collect();
            shapes = vec![FieldShape::default(); max];
            for f in &def.fields {
                if f.pos >= 1 {
                    shapes[f.pos as usize - 1] = FieldShape {
                        list: f.shape != catalog::model::Shape::Single,
                        group: f.group.clone(),
                        refto: f.refspec.as_ref().map(|r| r.file.clone()),
                    };
                }
            }
            for f in &def.fields {
                let ty = match &f.ty {
                    catalog::FieldType::Date => FieldType::Date,
                    catalog::FieldType::Time => FieldType::Time,
                    catalog::FieldType::DateTime => FieldType::DateTime,
                    catalog::FieldType::Number(Some(s)) => FieldType::Number { scale: *s },
                    _ => FieldType::Text,
                };
                if f.pos >= 1 {
                    fields[f.pos as usize - 1] = FieldInfo { name: f.name.clone(), ty, checked: f.checked };
                }
            }
        }
        let mut computed = Vec::new();
        if let Some(def) = &m.def {
            for f in def.fields.iter().filter(|f| f.is_virtual()) {
                let ty = match &f.ty {
                    catalog::FieldType::Date => FieldType::Date,
                    catalog::FieldType::Time => FieldType::Time,
                    catalog::FieldType::DateTime => FieldType::DateTime,
                    catalog::FieldType::Number(Some(s)) => FieldType::Number { scale: *s },
                    _ => FieldType::Text,
                };
                computed.push((f.name.clone(), f.group.clone(), ty));
            }
        }
        let mut folds: Vec<u8> = vec![0; fields.len()];
        if let Some(def) = &m.def {
            for f in &def.fields {
                // only a text field compares by a collation of its own (a case-blind or natural one)
                if f.pos >= 1 && (f.pos as usize) <= folds.len() && matches!(f.ty, catalog::FieldType::Text) {
                    folds[f.pos as usize - 1] = u8::from(f.ci) | (u8::from(f.natural) << 1);
                }
            }
        }
        Some(FileInfo { name: m.row.name.clone(), keyspace: m.row.ks, fields, shapes, computed, folds })
    }

    fn computed_member(&self, file: &str, id: &str, record: &str, name: &str) -> Option<Result<(String, bool), String>> {
        let st = self.state();
        let m = st.file(file).ok().flatten()?;
        let f = m.def.as_ref()?.field(name).filter(|f| f.is_virtual())?;
        Some(catalog::computed::compute_answer(&st, &m.row.name, f, id.as_bytes(), record.as_bytes(), std::time::Duration::from_secs(5), 0).map(|a| (a.text, a.invalid)))
    }
}
