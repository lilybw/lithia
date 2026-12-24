// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The attributes manifests ask of the ecosystem and the path they reach lithia by, by how they declare their
//! dependencies (spec §4.3).

use std::path::PathBuf;

use super::*;

/// The attributes `manifest` asks for, as written inside `#[…]`.
fn asked(manifest: &str, workspace: Option<&str>) -> Vec<String> {
    let found: Vec<Attribute> = attributes(manifest, workspace).expect("the manifest is TOML");
    found.iter().map(|attribute: &Attribute| attribute.to_string()).collect()
}

/// A directory of its own under the system's temporary one, emptied.
fn scratch(name: &str) -> PathBuf {
    let dir: PathBuf = std::env::temp_dir().join(format!("lithia-ecosystem-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the directory is made");
    dir
}

#[test]
fn linbo_derives_its_schema_on_the_values_view_and_lita_adds_nothing() {
    let linbo: Option<&EcosystemCrate> = MEMBERS.iter().find(|member: &&EcosystemCrate| member.package == "linbo");
    let schema: &[(Option<ViewKind>, &str)] = &[(Some(ViewKind::Dto), "derive($crate::Schema)")];
    assert_eq!(linbo.map(|member: &EcosystemCrate| member.attributes), Some(schema));
    assert_eq!(asked("[dependencies]\nlinbo = \"0.1\"\n", None), ["derive(::linbo::Schema)"]);
    assert_eq!(asked("[dependencies.linbo]\nversion = \"0.1\"\n", None), ["derive(::linbo::Schema)"]);
    let found: Vec<Attribute> = attributes("[dependencies]\nlinbo = \"0.1\"\n", None).expect("TOML");
    assert_eq!((found[0].package(), found[0].as_str()), ("linbo", "derive(::linbo::Schema)"));
    // The view goes with the attribute, under a `cfg_attr` too.
    assert_eq!(found[0].view(), Some(ViewKind::Dto));
    let optional: &str = "[dependencies]\nlinbo = { version = \"0.1\", optional = true }\n";
    let found: Vec<Attribute> = attributes(optional, None).expect("TOML");
    assert_eq!(found.iter().map(Attribute::view).collect::<Vec<Option<ViewKind>>>(), [Some(ViewKind::Dto)]);
    assert!(asked("[dependencies]\nlita = \"0.1\"\ntokio = \"1\"\nserde = \"1\"\n", None).is_empty());
    assert!(asked("[package]\nname = \"linbo\"\n", None).is_empty());
}

#[test]
fn a_renamed_dependency_is_named_by_its_key() {
    let manifest: &str = "[dependencies]\nschema = { package = \"linbo\", version = \"0.1\" }\n";
    assert_eq!(asked(manifest, None), ["derive(::schema::Schema)"]);
    let dashed: &str = "[dependencies]\nmy-schema = { package = \"linbo\", version = \"0.1\" }\n";
    assert_eq!(asked(dashed, None), ["derive(::my_schema::Schema)"]);
    // A key of a member's name for another package is that package.
    assert!(asked("[dependencies]\nlinbo = { package = \"linbo-fork\", version = \"0.1\" }\n", None).is_empty());
}

#[test]
fn a_workspace_dependency_is_read_from_its_root() {
    let member: &str = "[dependencies]\nlinbo = { workspace = true }\nschema = { workspace = true }\n";
    let root: &str = "[workspace]\nmembers = [\"a\"]\n\n[workspace.dependencies]\nlinbo = \"0.1\"\n\
                      schema = { package = \"linbo\", version = \"0.1\" }\n";
    assert_eq!(asked(member, Some(root)), ["derive(::linbo::Schema)", "derive(::schema::Schema)"]);
    // Without its root, a dependency is the package of its key.
    assert_eq!(asked(member, None), ["derive(::linbo::Schema)"]);
    // A package that is its workspace's root inherits from itself.
    let own: &str = "[workspace.dependencies]\nschema = { package = \"linbo\", version = \"0.1\" }\n\n\
                     [dependencies]\nschema = { workspace = true }\n";
    assert_eq!(asked(own, None), ["derive(::schema::Schema)"]);
}

#[test]
fn an_optional_dependency_adds_its_attributes_under_the_features_that_build_it() {
    let implicit: &str = "[dependencies]\nlinbo = { version = \"0.1\", optional = true }\n\n\
                          [features]\nfull = [\"linbo/derive\"]\n";
    assert_eq!(asked(implicit, None), ["cfg_attr(feature = \"linbo\", derive(::linbo::Schema))"]);
    let renamed: &str = "[dependencies]\nschema = { package = \"linbo\", version = \"0.1\", optional = true }\n";
    assert_eq!(asked(renamed, None), ["cfg_attr(feature = \"schema\", derive(::schema::Schema))"]);
    let explicit: &str = "[dependencies]\nlinbo = { version = \"0.1\", optional = true }\n\n\
                          [features]\nnet = [\"dep:linbo\"]\nfull = [\"net\", \"linbo/derive\"]\n\
                          lean = [\"linbo?/derive\"]\n";
    assert_eq!(
        asked(explicit, None),
        ["cfg_attr(any(feature = \"full\", feature = \"net\"), derive(::linbo::Schema))"]
    );
    let one: &str =
        "[dependencies]\nlinbo = { version = \"0.1\", optional = true }\n\n[features]\nschema = [\"dep:linbo\"]\n";
    assert_eq!(asked(one, None), ["cfg_attr(feature = \"schema\", derive(::linbo::Schema))"]);
    let inherited: &str = "[dependencies]\nlinbo = { workspace = true, optional = true }\n";
    assert_eq!(
        asked(inherited, Some("[workspace.dependencies]\nlinbo = \"0.1\"\n")),
        ["cfg_attr(feature = \"linbo\", derive(::linbo::Schema))"]
    );
}

#[test]
fn a_target_table_adds_its_attributes_under_its_cfg() {
    let unix: &str = "[target.'cfg(unix)'.dependencies]\nlinbo = \"0.1\"\n";
    assert_eq!(asked(unix, None), ["cfg_attr(unix, derive(::linbo::Schema))"]);
    let both: &str = "[target.'cfg(target_os = \"linux\")'.dependencies]\n\
                      linbo = { version = \"0.1\", optional = true }\n";
    assert_eq!(
        asked(both, None),
        ["cfg_attr(all(target_os = \"linux\", feature = \"linbo\"), derive(::linbo::Schema))"]
    );
    let two: &str =
        "[target.'cfg(unix)'.dependencies]\nlinbo = \"0.1\"\n\n[target.'cfg(windows)'.dependencies]\nlinbo = \"0.1\"\n";
    assert_eq!(asked(two, None), ["cfg_attr(any(unix, windows), derive(::linbo::Schema))"]);
    // A table that builds it always makes the attribute unconditional, and it is emitted once.
    let always: &str = "[dependencies]\nlinbo = \"0.1\"\n\n[target.'cfg(unix)'.dependencies]\nlinbo = \"0.1\"\n";
    assert_eq!(asked(always, None), ["derive(::linbo::Schema)"]);
    // No `cfg` names a whole target triple.
    assert!(asked("[target.x86_64-unknown-linux-gnu.dependencies]\nlinbo = \"0.1\"\n", None).is_empty());
}

#[test]
fn dev_and_build_dependencies_add_nothing() {
    let manifest: &str = "[dev-dependencies]\nlinbo = \"0.1\"\n\n[build-dependencies]\nlinbo = \"0.1\"\n\n\
                          [target.'cfg(unix)'.dev-dependencies]\nlinbo = \"0.1\"\n\n\
                          [target.'cfg(unix)'.build-dependencies]\nlinbo = \"0.1\"\n";
    assert!(asked(manifest, None).is_empty());
}

#[test]
fn a_manifest_not_read_or_not_toml_is_an_error_and_the_compiled_crate_then_has_no_attributes() {
    let absent: PathBuf = scratch("absent").join("nothing");
    assert!(read(&absent).expect_err("no manifest").to_string().starts_with("could not read"));
    assert!(cached(&absent).attributes.is_empty());
    assert!(attributes("[dependencies\n", None).expect_err("not TOML").to_string().starts_with("a manifest is not"));
    let broken: PathBuf = scratch("broken");
    std::fs::write(broken.join("Cargo.toml"), "[dependencies\n").expect("written");
    assert!(read(&broken).expect_err("not TOML").to_string().starts_with("could not parse"));
    assert!(cached(&broken).attributes.is_empty());
    let _ = std::fs::remove_dir_all(broken);
}

#[test]
fn a_package_reads_its_workspace_root_as_cargo_finds_it() {
    let workspace: PathBuf = scratch("workspace");
    let member: PathBuf = workspace.join("crates").join("a");
    std::fs::create_dir_all(&member).expect("made");
    std::fs::write(
        workspace.join("Cargo.toml"),
        "[workspace.dependencies]\nschema = { package = \"linbo\", version = \"0.1\" }\n",
    )
    .expect("written");
    // A manifest above that is no workspace's root is passed by.
    std::fs::write(workspace.join("crates").join("Cargo.toml"), "[package]\nname = \"b\"\n").expect("written");
    std::fs::write(member.join("Cargo.toml"), "[dependencies]\nschema = { workspace = true }\n").expect("written");
    assert_eq!(read(&member).expect("read")[0].as_str(), "derive(::schema::Schema)");
    // `package.workspace` names the root.
    let elsewhere: PathBuf = workspace.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("made");
    std::fs::write(
        elsewhere.join("Cargo.toml"),
        "[workspace.dependencies]\nlb = { package = \"linbo\", version = \"0.1\" }\n",
    )
    .expect("written");
    std::fs::write(
        member.join("Cargo.toml"),
        "[package]\nworkspace = \"../../elsewhere\"\n\n[dependencies]\nlb = { workspace = true }\n",
    )
    .expect("written");
    assert_eq!(read(&member).expect("read")[0].as_str(), "derive(::lb::Schema)");
    let _ = std::fs::remove_dir_all(workspace);
}

#[test]
fn the_compiled_crates_attributes_are_read_again_when_a_manifest_changes() {
    let dir: PathBuf = scratch("cached");
    let manifest: PathBuf = dir.join("Cargo.toml");
    std::fs::write(&manifest, "[dependencies]\nlinbo = \"0.1\"\n").expect("written");
    assert_eq!(cached(&dir).attributes[0].as_str(), "derive(::linbo::Schema)");
    let renamed: &str = "[dependencies]\nschema = { package = \"linbo\", version = \"0.1\" }\n";
    std::fs::write(&manifest, renamed).expect("written");
    // A file system may keep a modification time no finer than a second, so the change is dated apart.
    let later: SystemTime = SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&manifest)
        .and_then(|file: std::fs::File| file.set_modified(later))
        .expect("dated");
    assert_eq!(cached(&dir).attributes[0].as_str(), "derive(::schema::Schema)");
    std::fs::remove_file(&manifest).expect("removed");
    assert!(cached(&dir).attributes.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn each_view_is_named_by_its_suffix_after_its_types_name_and_by_its_label_in_types() {
    let views: [ViewKind; 4] = [ViewKind::Own, ViewKind::Accessor, ViewKind::Setter, ViewKind::Dto];
    assert_eq!(views.map(ViewKind::suffix), ["", "Accessor", "Setter", "Dto"]);
    assert_eq!(views.map(ViewKind::label), ["Own", "Accessor", "Setter", "Dto"]);
}

/// The path and names by which `manifest` reaches lithia, facades found among `members`.
fn reached(manifest: &str, workspace: Option<&str>, members: &[EcosystemCrate]) -> (String, Vec<String>) {
    let parse = |text: &str| -> Table { text.parse::<Table>().expect("the manifest is TOML") };
    let found: LithiaPath = lithia_of_tables(&parse(manifest), workspace.map(parse).as_ref(), members);
    (found.path().to_owned(), found.names().to_vec())
}

#[test]
fn lithia_is_reached_by_its_dependencys_name() {
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(|name: &&str| (*name).to_owned()).collect() };
    let usual: &str = "[dependencies]\nlithia = { package = \"lithia-core\", version = \"1\" }\n";
    assert_eq!(reached(usual, None, MEMBERS), ("::lithia".to_owned(), names(&["lithia"])));
    let renamed: &str = "[dependencies]\nre-active = { package = \"lithia-core\", version = \"1\" }\n";
    assert_eq!(reached(renamed, None, MEMBERS), ("::re_active".to_owned(), names(&["lithia", "re_active"])));
    // Unrenamed, a dependency is named by the library's name, `lithia`.
    assert_eq!(reached("[dependencies]\nlithia-core = \"1\"\n", None, MEMBERS).0, "::lithia");
    let inherited: &str = "[dependencies]\nreactive = { workspace = true }\n";
    let root: &str = "[workspace.dependencies]\nreactive = { package = \"lithia-core\", version = \"1\" }\n";
    assert_eq!(reached(inherited, Some(root), MEMBERS).0, "::reactive");
    // Tests and doctests build with dev-dependencies, and a target's table counts.
    let dev: &str = "[target.'cfg(unix)'.dev-dependencies]\nr = { package = \"lithia-core\", version = \"1\" }\n";
    assert_eq!(reached(dev, None, MEMBERS).0, "::r");
    // lithia-core's own tests and doctests name it by its library.
    assert_eq!(reached("[package]\nname = \"lithia-core\"\n", None, MEMBERS).0, "::lithia");
    assert_eq!(reached("[dependencies]\ntokio = \"1\"\n", None, MEMBERS), ("::lithia".to_owned(), names(&["lithia"])));
    let parsed: LithiaPath = lithia(renamed, None).expect("TOML");
    assert_eq!(parsed.path(), "::re_active");
    assert!(lithia("[dependencies\n", None).is_err());
}

#[test]
fn lithia_is_reached_through_a_facade_that_re_exports_it() {
    let facade: &[EcosystemCrate] =
        &[EcosystemCrate { package: "lita", attributes: &[], lithia: Some("$crate::lithia") }];
    let manifest: &str = "[dependencies]\nui = { package = \"lita\", version = \"1\" }\n";
    let (path, names): (String, Vec<String>) = reached(manifest, None, facade);
    assert_eq!((path.as_str(), names.as_slice()), ("::ui::lithia", ["lithia".to_owned(), "ui".to_owned()].as_slice()));
    // A dependency on lithia-core itself wins, and the facade's calls are still lithia's.
    let both: &str = "[dependencies]\nlita = \"1\"\nreactive = { package = \"lithia-core\", version = \"1\" }\n";
    let (path, names): (String, Vec<String>) = reached(both, None, facade);
    assert_eq!((path.as_str(), names.len()), ("::reactive", 3));
    // A member that re-exports nothing is no way to lithia.
    assert_eq!(reached(manifest, None, MEMBERS).0, "::lithia");
}

#[test]
fn the_compiled_crates_path_to_lithia_is_read_with_its_attributes() {
    let dir: PathBuf = scratch("lithia");
    std::fs::write(dir.join("Cargo.toml"), "[dependencies]\nr = { package = \"lithia-core\", version = \"1\" }\n")
        .expect("written");
    assert_eq!(cached(&dir).lithia.path(), "::r");
    assert_eq!(cached(&scratch("lithia-absent").join("nothing")).lithia, LithiaPath::default());
    let _ = std::fs::remove_dir_all(dir);
}
