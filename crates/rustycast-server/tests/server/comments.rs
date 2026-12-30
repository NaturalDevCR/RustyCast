//! Editorial comments on tracks and CSV import validation.

use super::rules::invite;
use super::*;

#[test]
fn editorial_comments_stay_off_audio_files_and_public_pages() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    s.wait("analysis", || {
        let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
        stats["tracks"] == 6 && stats["pending"] == 0
    });

    let song = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"][0].clone();
    let id = song["id"].as_i64().unwrap();
    let rel_path = song["path"].as_str().unwrap();
    let audio_path = s.app.config.media_dir.join(rel_path);
    let bytes_before = std::fs::read(&audio_path).unwrap();
    let mtime_before = std::fs::metadata(&audio_path).unwrap().modified().unwrap();

    // Enable requests on the station so `/public/{slug}/tracks` is active too.
    let mut current =
        s.api(&admin, "GET", &format!("/stations/{station}/settings"), Value::Null).ok();
    current["settings"]["requests"]["enabled"] = json!(true);
    current["settings"]["public_page"] = json!(true);
    let slug = current["slug"].as_str().unwrap().to_owned();
    s.api(&admin, "PUT", &format!("/stations/{station}/settings"), current).ok();
    let base = format!("/stations/{station}/playlists");
    let list = s.api(&admin, "POST", &base, json!({ "name": "Rotation" })).ok()["id"].clone();
    s.api(&admin, "POST", &format!("{base}/{list}/tracks"), json!({ "tracks": [id] })).ok();

    let secret_word = "xilofonistaEditorialPrivado";
    let note = format!("  Criterio curatorial interno {secret_word}.  ");
    let saved =
        s.api(&admin, "PUT", &format!("/tracks/{id}/comment"), json!({ "comment": note })).ok();
    assert_eq!(saved["comment"], format!("Criterio curatorial interno {secret_word}."));

    // Audio file on disk was never modified.
    assert_eq!(std::fs::read(&audio_path).unwrap(), bytes_before);
    assert_eq!(std::fs::metadata(&audio_path).unwrap().modified().unwrap(), mtime_before);

    // Public endpoints never expose or search editorial comments.
    let nobody = Client::default();
    for public_path in [
        format!("/public/{slug}"),
        format!("/public/{slug}/page"),
        format!("/public/{slug}/tracks"),
    ] {
        let body =
            String::from_utf8(s.api(&nobody, "GET", &public_path, Value::Null).body).unwrap();
        assert!(!body.contains("comment"), "{public_path}: {body}");
        assert!(!body.contains(secret_word), "{public_path}: {body}");
    }
    let searched = s
        .api(&nobody, "GET", &format!("/public/{slug}/tracks?search={secret_word}"), Value::Null)
        .ok();
    assert_eq!(searched["total"], 0);

    // Validation errors and clearing.
    for bad in [
        json!({ "comment": "x".repeat(2001) }),
        json!({ "comment": "bad\u{0000}char" }),
        json!({ "extra": "field" }),
    ] {
        assert_eq!(s.api(&admin, "PUT", &format!("/tracks/{id}/comment"), bad).status, 422);
    }
    assert_eq!(
        s.api(&admin, "PUT", "/tracks/999999/comment", json!({ "comment": "hi" })).status,
        404
    );
    let cleared =
        s.api(&admin, "PUT", &format!("/tracks/{id}/comment"), json!({ "comment": "   " })).ok();
    assert_eq!(cleared["comment"], "");
    s.shut_down();
}

#[test]
fn comment_permissions_and_288_row_csv_importer() {
    let s = Server::new();
    let admin = s.admin();
    let station = s.station(&admin);
    let other = s.api(&admin, "POST", "/stations", json!({ "name": "Other" })).ok()["id"].clone();

    let song = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok()["tracks"][0].clone();
    let first_id = song["id"].as_i64().unwrap();

    let viewer = invite(&s, &admin, "Vic", "viewer", Value::Null);
    let operator = invite(&s, &admin, "Oli", "operator", Value::Null);
    let limited = invite(&s, &admin, "Mia", "manager", json!([other]));
    let nobody = Client::default();

    let key_resp = s
        .api(
            &admin,
            "POST",
            "/api-keys",
            json!({ "name": "Importer", "role": "manager", "stations": null }),
        )
        .ok();
    let key = key_resp["key"].as_str().unwrap();
    let manager_key = Client::default().with("authorization", &format!("Bearer {key}"));

    assert_eq!(
        s.api(&nobody, "PUT", &format!("/tracks/{first_id}/comment"), json!({ "comment": "x" }))
            .status,
        401
    );
    assert_eq!(
        s.api(
            &nobody,
            "POST",
            "/tracks/comments",
            json!({ "csv": "id,artist,title,comment\n1,a,b,c", "dry_run": true })
        )
        .status,
        401
    );

    for client in [&viewer, &operator] {
        assert_eq!(s.api(client, "GET", &format!("/tracks/{first_id}"), Value::Null).status, 200);
        assert_eq!(
            s.api(client, "PUT", &format!("/tracks/{first_id}/comment"), json!({ "comment": "x" }))
                .status,
            403
        );
        assert_eq!(
            s.api(
                client,
                "POST",
                "/tracks/comments",
                json!({ "csv": "id,artist,title,comment\n1,a,b,c", "dry_run": true })
            )
            .status,
            403
        );
    }

    // Restrict the "Songs" folder to `station` 1, and share a playlist with `other`.
    s.api(&admin, "PUT", "/folders/stations", json!({ "path": "Songs", "stations": [station] }))
        .ok();
    let base = format!("/stations/{station}/playlists");
    let shared_src = s.api(&admin, "POST", &base, json!({ "name": "Shared" })).ok()["id"].clone();
    s.api(&admin, "POST", &format!("{base}/{shared_src}/tracks"), json!({ "tracks": [first_id] }))
        .ok();
    s.api(
        &admin,
        "POST",
        &format!("/stations/{other}/playlists"),
        json!({ "name": "Shared", "source": shared_src }),
    )
    .ok();

    // `limited` hears `first_id` via the shared playlist, so GET works, but cannot edit or probe via CSV.
    assert_eq!(s.api(&limited, "GET", &format!("/tracks/{first_id}"), Value::Null).status, 200);
    assert_eq!(
        s.api(&limited, "PUT", &format!("/tracks/{first_id}/comment"), json!({ "comment": "x" }))
            .status,
        404
    );
    let probe = s
        .api(
            &limited,
            "POST",
            "/tracks/comments",
            json!({
                "csv": format!("ID pista,Artista,Título,Comentario\n{first_id},Wrong,Wrong,Test\n"),
                "dry_run": true
            }),
        )
        .ok();
    assert_eq!(probe["rows"][0]["problem"], "not found", "does not leak artist/title");

    // Seed 288 tracks in the store matching the Spanish guide CSV structure and verify 288-row import.
    let mut ids = Vec::with_capacity(288);
    let mut csv = String::from(
        "\u{feff}Código,ID de lista,Lista,Hora,Noches de apertura,ID pista,Artista,Título,Duración,Energía,Comentario,Dato 1,Fuente 1,Dato 2,Fuente 2,Dato 3,Fuente 3,Dato 4,Fuente 4\n",
    );
    for i in 1..=288 {
        let artist = format!("Artist {i}");
        let title = format!("Title {i} (2021 Remaster)");
        let id = s
            .app
            .store
            .save_file(&rustycast_store::FileInfo {
                path: format!("Evening/track_{i:03}.mp3"),
                size: 2048,
                artist: artist.clone(),
                title: title.clone(),
                ..Default::default()
            })
            .unwrap();
        ids.push(id);
        csv.push_str(&format!(
            "A,121,Piano y canción de autor,19:00–20:00,Lunes,{id},\"{artist}\",\"{title}\",3:30,\"5,1\",\"Justificación editorial número {i} para la selección.\",GRAMMY,https://example.com,,,,,,\n"
        ));
    }

    // Pre-existing manual comment on the first track must be protected.
    s.api(
        &manager_key,
        "PUT",
        &format!("/tracks/{}/comment", ids[0]),
        json!({ "comment": "Comentario manual previo." }),
    )
    .ok();

    let playlists_before =
        s.api(&admin, "GET", &format!("/stations/{station}/playlists"), Value::Null).ok();

    let preview = s
        .api(&manager_key, "POST", "/tracks/comments", json!({ "csv": csv, "dry_run": true }))
        .ok();
    assert_eq!(
        (
            preview["total"].as_u64(),
            preview["create"].as_u64(),
            preview["protected"].as_u64(),
            preview["invalid"].as_u64(),
            preview["changed"].as_u64(),
        ),
        (Some(288), Some(287), Some(1), Some(0), Some(287))
    );
    assert_eq!(
        s.api(&admin, "GET", &format!("/tracks/{}", ids[1]), Value::Null).ok()["comment"],
        ""
    );

    let imported = s
        .api(&manager_key, "POST", "/tracks/comments", json!({ "csv": csv, "dry_run": false }))
        .ok();
    assert_eq!(
        (imported["changed"].as_u64(), imported["protected"].as_u64()),
        (Some(287), Some(1))
    );
    assert_eq!(
        s.api(&admin, "GET", &format!("/tracks/{}", ids[0]), Value::Null).ok()["comment"],
        "Comentario manual previo."
    );
    assert_eq!(
        s.api(&admin, "GET", &format!("/tracks/{}", ids[287]), Value::Null).ok()["comment"],
        "Justificación editorial número 288 para la selección."
    );

    // Playlists and programming were not touched.
    let playlists_after =
        s.api(&admin, "GET", &format!("/stations/{station}/playlists"), Value::Null).ok();
    assert_eq!(playlists_before, playlists_after);

    // With overwrite: true, the protected track is updated too.
    let overwritten = s
        .api(
            &manager_key,
            "POST",
            "/tracks/comments",
            json!({ "csv": csv, "dry_run": false, "overwrite": true }),
        )
        .ok();
    assert_eq!(
        (overwritten["changed"].as_u64(), overwritten["unchanged"].as_u64()),
        (Some(1), Some(287))
    );
    assert_eq!(
        s.api(&admin, "GET", &format!("/tracks/{}", ids[0]), Value::Null).ok()["comment"],
        "Justificación editorial número 1 para la selección."
    );

    // Artist/title mismatch returns 409 when dry_run is false unless skip_invalid is true.
    let bad_csv = format!(
        "ID pista,Artista,Título,Comentario\n{},Wrong Artist,Title 1 (2021 Remaster),Nuevo\n",
        ids[0]
    );
    assert_eq!(
        s.api(
            &manager_key,
            "POST",
            "/tracks/comments",
            json!({ "csv": bad_csv, "dry_run": false, "overwrite": true })
        )
        .status,
        409
    );
    s.shut_down();
}
