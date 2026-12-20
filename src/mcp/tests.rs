use serde_json::{Value, json};

use super::{PROTOCOL_VERSIONS, Server};
use crate::models::CARDS_PATH;
use crate::store::Store;

fn server() -> Server {
    let mut store = Store::open_in_memory().unwrap();
    store.import_cards_from_json(CARDS_PATH).unwrap();
    Server::new(store)
}

fn request(s: &mut Server, id: i64, method: &str, params: Value) -> Value {
    s.handle(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
        .expect("a request gets a response")
}

/// Calls a tool, returning its structured result, or its error text.
fn call(s: &mut Server, tool: &str, args: Value) -> Result<Value, String> {
    let r = request(
        s,
        1,
        "tools/call",
        json!({ "name": tool, "arguments": args }),
    );
    let result = &r["result"];
    if result["isError"] == json!(true) {
        return Err(result["content"][0]["text"].as_str().unwrap().to_string());
    }
    // The text content repeats the structured result.
    let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, result["structuredContent"]);
    Ok(result["structuredContent"].clone())
}

fn vex(s: &mut Server) -> Value {
    let list = std::fs::read_to_string("tests/fixtures/vex.txt").unwrap();
    call(s, "import_deck", json!({ "decklist": list, "name": "Vex" })).unwrap()
}

#[test]
fn negotiates_the_protocol_version() {
    let mut s = server();
    let r = request(
        &mut s,
        1,
        "initialize",
        json!({ "protocolVersion": "2025-03-26" }),
    );
    assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(r["result"]["serverInfo"]["name"], "rift-shell");
    assert!(r["result"]["capabilities"]["tools"].is_object());
    let r = request(
        &mut s,
        2,
        "initialize",
        json!({ "protocolVersion": "1999-01-01" }),
    );
    assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
}

#[test]
fn speaks_json_rpc() {
    let mut s = server();
    // Notifications get no reply.
    assert_eq!(
        s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
        None
    );
    assert_eq!(s.handle_line("   "), None);
    let r: Value = serde_json::from_str(&s.handle_line("{not json").unwrap()).unwrap();
    assert_eq!(r["error"]["code"], -32700);
    let r = request(&mut s, 7, "resources/list", json!({}));
    assert_eq!(r["id"], 7);
    assert_eq!(r["error"]["code"], -32601);
    assert_eq!(request(&mut s, 8, "ping", json!({}))["result"], json!({}));
    let r = request(&mut s, 9, "tools/call", json!({ "name": "nope" }));
    assert_eq!(r["error"]["code"], -32602);
    // A batch gets a batch back, without the notifications.
    let r = s
        .handle(&json!([
            { "jsonrpc": "2.0", "id": 1, "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/initialized" },
        ]))
        .unwrap();
    assert_eq!(r.as_array().unwrap().len(), 1);
}

#[test]
fn lists_tools_with_schemas() {
    let mut s = server();
    let r = request(&mut s, 1, "tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), tools.len(), "tool names are unique");
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        assert!(!t["description"].as_str().unwrap().is_empty());
        // Every required argument is described.
        for req in t["inputSchema"]["required"].as_array().unwrap() {
            assert!(t["inputSchema"]["properties"][req.as_str().unwrap()].is_object());
        }
    }
    let delete = tools.iter().find(|t| t["name"] == "delete_deck").unwrap();
    assert_eq!(delete["annotations"]["destructiveHint"], true);
}

#[test]
fn searches_and_reads_cards() {
    let mut s = server();
    let r = call(
        &mut s,
        "search_cards",
        json!({ "query": "jinx", "types": ["Unit"] }),
    )
    .unwrap();
    let names: Vec<&str> = r["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Jinx - Demolitionist"), "{names:?}");
    assert_eq!(r["total"].as_u64().unwrap() as usize, names.len());

    let r = call(
        &mut s,
        "search_cards",
        json!({ "domains": ["fury"], "energy": "2-3", "limit": 5 }),
    )
    .unwrap();
    assert!(r["total"].as_u64().unwrap() > 5);
    for c in r["cards"].as_array().unwrap() {
        assert!(c["domains"].as_array().unwrap().contains(&json!("Fury")));
        assert!((2..=3).contains(&c["energy"].as_u64().unwrap()));
    }
    assert!(
        call(&mut s, "search_cards", json!({ "domains": ["purple"] }))
            .unwrap_err()
            .contains("unknown domain purple")
    );

    // By name or by code, icons spelled out.
    let c = call(&mut s, "get_card", json!({ "card": "jinx, loose cannon" })).unwrap();
    assert_eq!(c["code"], "OGN-251/298");
    let c = call(&mut s, "get_card", json!({ "card": "OGN-030" })).unwrap();
    assert_eq!(c["name"], "Jinx - Demolitionist");
    let text = c["text"].as_str().unwrap();
    assert!(text.contains("[Fury]") && !text.contains(":rb_"), "{text}");
    assert!(
        c["other_printings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["code"] == "OGN-030a/298")
    );
    assert!(
        call(&mut s, "get_card", json!({}))
            .unwrap_err()
            .contains("card is required")
    );
}

#[test]
fn imports_analyses_and_exports_a_deck() {
    let mut s = server();
    let d = vex(&mut s);
    assert_eq!(d["name"], "Vex");
    assert_eq!(d["legal"], true, "{}", d["problems"]);
    assert_eq!(d["counts"]["main_deck"], 40);
    assert_eq!(d["domains"], json!(["Calm", "Chaos"]));

    let listed = call(&mut s, "list_decks", json!({})).unwrap();
    assert_eq!(listed["decks"][0]["name"], "Vex");

    let a = call(&mut s, "analyze_deck", json!({ "deck": "vex" })).unwrap();
    assert_eq!(a["energy_curve"]["cards"], 40);
    let p = a["opening_hand"]["chance_at_least_one"].as_f64().unwrap();
    assert!(p > 0.0 && p < 1.0);
    assert_eq!(a["power_by_domain"][0]["runes"], 6);

    let h = call(&mut s, "draw_hand", json!({ "deck": "vex" })).unwrap();
    assert_eq!(h["hand"].as_array().unwrap().len(), 4);

    // A deck code round-trips through import.
    let code = call(
        &mut s,
        "export_deck",
        json!({ "deck": "vex", "format": "code" }),
    )
    .unwrap();
    let again = call(
        &mut s,
        "import_deck",
        json!({ "decklist": code["text"], "name": "Vex again" }),
    )
    .unwrap();
    assert_eq!(again["counts"], d["counts"]);
    let list = call(&mut s, "export_deck", json!({ "deck": "Vex again" })).unwrap();
    assert!(list["text"].as_str().unwrap().starts_with("# Legend\n"));

    // Two decks now start with "Vex": the exact name still picks one.
    assert!(
        call(&mut s, "get_deck", json!({ "deck": "Ve" }))
            .unwrap_err()
            .contains("more than one deck")
    );
    assert_eq!(
        call(&mut s, "get_deck", json!({ "deck": "Vex" })).unwrap()["name"],
        "Vex"
    );
}

#[test]
fn builds_a_deck_within_the_rules() {
    let mut s = server();
    call(&mut s, "create_deck", json!({ "name": "Jinx" })).unwrap();
    let r = call(
        &mut s,
        "add_cards",
        json!({ "deck": "Jinx", "card": "Loose Cannon" }),
    )
    .unwrap();
    assert_eq!(r["added"], 1);
    assert_eq!(r["deck"]["domains"], json!(["Fury", "Chaos"]));

    // The first champion unit becomes the chosen champion; a 4th copy is
    // refused.
    let r = call(
        &mut s,
        "add_cards",
        json!({ "deck": "Jinx", "card": "OGN-030/298", "quantity": 5 }),
    )
    .unwrap();
    assert_eq!(r["added"], 3);
    assert_eq!(r["deck"]["chosen_champion"], "Jinx - Demolitionist");
    assert!(
        r["refused"].as_str().unwrap().contains("the max is 3"),
        "{r}"
    );

    let r = call(
        &mut s,
        "add_cards",
        json!({ "deck": "Jinx", "card": "Calm Rune" }),
    )
    .unwrap();
    assert_eq!(r["added"], 0);
    assert!(
        r["refused"]
            .as_str()
            .unwrap()
            .contains("outside Fury/Chaos")
    );

    let r = call(
        &mut s,
        "add_cards",
        json!({ "deck": "Jinx", "card": "Cleave", "quantity": 2, "board": "sideboard" }),
    )
    .unwrap();
    assert_eq!(r["deck"]["counts"]["sideboard"], 2);

    let r = call(
        &mut s,
        "remove_cards",
        json!({ "deck": "Jinx", "card": "Cleave", "quantity": 3, "board": "sideboard" }),
    )
    .unwrap();
    assert_eq!(r["removed"], 2);
    assert!(
        call(
            &mut s,
            "remove_cards",
            json!({ "deck": "Jinx", "card": "Cleave" })
        )
        .unwrap_err()
        .contains("has no OGN-004/298")
    );

    call(
        &mut s,
        "rename_deck",
        json!({ "deck": "Jinx", "name": "Jinx 2" }),
    )
    .unwrap();
    call(&mut s, "delete_deck", json!({ "deck": "jinx 2" })).unwrap();
    let listed = call(&mut s, "list_decks", json!({})).unwrap();
    assert_eq!(listed["decks"], json!([]));
}

#[test]
fn tracks_the_collection() {
    let mut s = server();
    vex(&mut s);
    let r = call(
        &mut s,
        "update_collection",
        json!({ "card": "Calm Rune", "set": 4 }),
    )
    .unwrap();
    assert_eq!(
        (r["owned_before"].clone(), r["owned"].clone()),
        (json!(0), json!(4))
    );
    let r = call(
        &mut s,
        "update_collection",
        json!({ "card": "Calm Rune", "add": -1 }),
    )
    .unwrap();
    assert_eq!(r["owned"], 3);
    assert!(
        call(
            &mut s,
            "update_collection",
            json!({ "card": "Calm Rune", "add": -9 })
        )
        .unwrap_err()
        .contains("only 3")
    );
    assert!(call(&mut s, "update_collection", json!({ "card": "Calm Rune" })).is_err());

    let c = call(&mut s, "get_collection", json!({})).unwrap();
    assert_eq!(c["copies"], 3);

    let needs = call(&mut s, "get_collection", json!({ "deck": "Vex" })).unwrap();
    let rune = needs["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == "Calm Rune")
        .unwrap();
    assert_eq!(
        (rune["needed"].clone(), rune["short"].clone()),
        (json!(6), json!(3))
    );
}

#[test]
fn values_decks_at_the_latest_prices() {
    let mut s = server();
    let d = vex(&mut s);
    assert_eq!(d["value"], Value::Null, "no prices fetched yet");

    // Every printing in the deck at $1, then at $2 the day after.
    let codes: Vec<String> = s.store.list_decks().unwrap().remove(0).unique_codes();
    let quotes = |cents| {
        codes
            .iter()
            .map(|c| crate::prices::Quote {
                card_code: c.clone(),
                cents,
                foil: false,
                product_id: 1,
            })
            .collect::<Vec<_>>()
    };
    s.store.save_prices("2026-01-01", &quotes(100)).unwrap();
    s.store.save_prices("2026-01-02", &quotes(200)).unwrap();

    // 40 main + 1 legend + 12 runes + 3 battlefields + 10 sideboard.
    let copies = 66.0;
    let expected = json!({ "usd": 2.0 * copies, "change_usd": copies, "unpriced_copies": 0 });
    let listed = call(&mut s, "list_decks", json!({})).unwrap();
    assert_eq!(listed["decks"][0]["value"], expected);
    let deck = call(&mut s, "get_deck", json!({ "deck": "Vex" })).unwrap();
    assert_eq!(deck["value"], expected);
    assert_eq!(deck["sections"][0]["cards"][0]["price_usd"], 2.0);
    let a = call(&mut s, "analyze_deck", json!({ "deck": "Vex" })).unwrap();
    assert_eq!(a["value"], expected);
}

#[test]
fn keeps_cards_in_storage_boxes() {
    let mut s = server();
    vex(&mut s);
    call(
        &mut s,
        "update_collection",
        json!({ "card": "Calm Rune", "set": 4 }),
    )
    .unwrap();

    // A box linked to the deck at creation; a bad deck creates no box.
    assert!(
        call(&mut s, "create_box", json!({ "name": "X", "deck": "nope" }))
            .unwrap_err()
            .contains("no deck named")
    );
    let b = call(
        &mut s,
        "create_box",
        json!({ "name": "Vex box", "deck": "vex" }),
    )
    .unwrap();
    assert_eq!(
        (b["deck"].clone(), b["copies"].clone()),
        (json!("Vex"), json!(0))
    );
    assert_eq!(b["copies_needed"], 66);
    call(&mut s, "create_box", json!({ "name": "Binder" })).unwrap();
    assert!(
        call(&mut s, "create_box", json!({ "name": "binder" }))
            .unwrap_err()
            .contains("already a box")
    );

    // Filling takes the free copies; the rest is missing.
    let f = call(&mut s, "fill_box", json!({ "box": "vex" })).unwrap();
    assert_eq!(f["moved"], 4);
    assert_eq!(f["copies_missing"], 62);
    assert!(
        call(&mut s, "fill_box", json!({ "box": "Binder" }))
            .unwrap_err()
            .contains("holds no deck")
    );

    // No copies are free now; taking some out frees them.
    assert!(
        call(
            &mut s,
            "put_in_box",
            json!({ "box": "Binder", "card": "Calm Rune", "add": 1 })
        )
        .unwrap_err()
        .contains("only 0 free")
    );
    let p = call(
        &mut s,
        "put_in_box",
        json!({ "box": "Vex box", "card": "Calm Rune", "set": 3 }),
    )
    .unwrap();
    assert_eq!(
        (p["in_box_before"].clone(), p["in_box"].clone()),
        (json!(4), json!(3))
    );
    let free = call(&mut s, "get_box", json!({})).unwrap();
    assert_eq!(free["copies"], 1);
    call(
        &mut s,
        "put_in_box",
        json!({ "box": "Binder", "card": "Calm Rune", "add": 1 }),
    )
    .unwrap();

    // A printing not owned is counted owned as it goes in.
    let p = call(
        &mut s,
        "put_in_box",
        json!({ "box": "Binder", "card": "OGN-030/298", "add": 2 }),
    )
    .unwrap();
    assert_eq!(p["newly_owned"], 2);
    let c = call(&mut s, "get_card", json!({ "card": "OGN-030/298" })).unwrap();
    assert_eq!(c["owned"], 2);
    assert_eq!(c["in_boxes"], json!([{ "box": "Binder", "copies": 2 }]));

    let l = call(&mut s, "list_boxes", json!({})).unwrap();
    assert_eq!(l["boxes"][0]["name"], "Vex box");
    assert_eq!(l["boxes"][0]["copies_missing"], 63);
    assert_eq!(l["boxes"][1]["copies"], 3);
    assert_eq!(l["unassigned"]["copies"], 0);

    call(&mut s, "link_box", json!({ "box": "Vex box" })).unwrap();
    call(
        &mut s,
        "rename_box",
        json!({ "box": "Vex box", "name": "Spare runes" }),
    )
    .unwrap();
    let b = call(&mut s, "get_box", json!({ "box": "spare" })).unwrap();
    assert_eq!(b["deck"], Value::Null);
    assert!(b.get("copies_missing").is_none());

    // Deleting a box unassigns its copies.
    let d = call(&mut s, "delete_box", json!({ "box": "Binder" })).unwrap();
    assert_eq!(d["copies_unassigned"], 3);
    assert_eq!(call(&mut s, "get_box", json!({})).unwrap()["copies"], 3);
    assert!(
        call(&mut s, "get_box", json!({ "box": "Binder" }))
            .unwrap_err()
            .contains("the boxes are Spare runes")
    );
}
