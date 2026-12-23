use super::*;

#[test]
fn item_ids_come_from_booth_links_or_plain_numbers() {
    for (text, id) in [
        ("https://booth.pm/ja/items/3456789", Some(3456789)),
        ("https://sample.booth.pm/items/3456789?utm=x", Some(3456789)),
        ("booth.pm/items/123", Some(123)),
        (" 42 ", Some(42)),
        ("https://example.com/items/3456789", None),
        ("https://booth.pm.example.com/items/1", None),
        ("https://booth.pm/ja/browse/3D", None),
        ("", None),
    ] {
        assert_eq!(item_id(text), id, "{text}");
    }
}

#[test]
fn a_page_gives_its_name_shop_and_link() {
    let json = r#"{
        "id": 7, "name": "Sample Outfit", "url": "https://shop.booth.pm/items/7",
        "description": "ignored", "price": "¥ 1,000",
        "shop": {"name": "Sample Shop", "subdomain": "shop"},
        "images": [{"original": "https://booth.pximg.net/a/1.jpg", "resized": "x"}, {"original": "https://booth.pximg.net/a/2.jpg"}]
    }"#;

    assert_eq!(
        parse_listing(json).unwrap().item,
        BoothItem {
            id: 7,
            name: "Sample Outfit".into(),
            shop: "Sample Shop".into(),
            url: "https://shop.booth.pm/items/7".into(),
        }
    );
    assert!(parse_listing("<html>").is_err());
}

#[test]
fn a_listing_carries_every_picture_and_every_download_name() {
    let json = r#"{
        "id": 7, "name": "Sample Outfit", "url": "https://shop.booth.pm/items/7",
        "shop": {"name": "Sample Shop", "subdomain": "shop"},
        "images": [{"original": "https://booth.pximg.net/a/1.jpg"}, {"original": "https://booth.pximg.net/a/2.jpg"}],
        "variations": [
            {"id": 1, "name": "Full", "price": 1300, "downloadables": [{"name": "Outfit_v1.0.zip"}, {"name": "Outfit_PSD.zip"}]},
            {"id": 2, "price": "free", "downloadables": null},
            {"id": 3}
        ]
    }"#;

    let listing = parse_listing(json).unwrap();
    assert_eq!(listing.images.len(), 2);
    assert_eq!(listing.files, ["Outfit_v1.0.zip", "Outfit_PSD.zip"]);
    let sold: Vec<(&str, Option<u64>)> = listing.page.variations.iter().map(|sold| (sold.name.as_str(), sold.price)).collect();
    assert_eq!(sold, [("Full", Some(1300)), ("", None), ("", None)]);
}

#[test]
fn search_results_give_each_card_id_name_and_shop_without_the_suggestions_booth_adds() {
    let html = r#"<ul><li class="item-card l-card " data-product-brand="sample" data-product-category="209" data-product-id="2345678" data-product-name="Salt &amp; Pepper &quot;Dress&quot;" data-product-price="100"><div class="item-card__shop-name">Sample &amp; Co</div></li>
        <li class="item-card l-card " data-product-brand="other" data-product-id="12" data-product-name="Second"></li>
        <li class="item-card l-card " data-product-brand="x" data-product-id="13" data-product-list="from market_search_search via no_result_suggest_multiline to market_item" data-product-name="Unrelated"></li>
        <li class="item-card l-card " data-product-name="no id"></li></ul>"#;

    assert_eq!(
        parse_search(html),
        [
            Card { id: 2345678, name: "Salt & Pepper \"Dress\"".into(), shop: "Sample & Co".into() },
            Card { id: 12, name: "Second".into(), shop: "other".into() },
        ]
    );
    assert!(parse_search("<html></html>").is_empty());
}

#[test]
fn urls_for_search_listing_and_small_pictures() {
    assert_eq!(search_url(" Marble Evening "), "https://booth.pm/ja/search/Marble%20Evening");
    assert_eq!(search_url("真冬"), "https://booth.pm/ja/search/%E7%9C%9F%E5%86%AC");
    assert_eq!(listing_url(7), "https://api.booth.pm/vroid/items/7");
    assert_eq!(
        small_image_url("https://booth.pximg.net/u/i/7/a_base_resized.jpg").as_deref(),
        Some("https://booth.pximg.net/c/300x300_a2_g5/u/i/7/a_base_resized.jpg")
    );
    assert_eq!(small_image_url("https://example.com/a.jpg"), None);
}

#[test]
fn a_shortcut_file_points_at_a_booth_item() {
    let shortcut = "[{000214A0-0000-0000-C000-000000000046}]\r\nProp3=19,11\r\n[InternetShortcut]\r\nIDList=\r\nURL=https://booth.pm/ja/items/3087170\r\n";
    assert_eq!(shortcut_item_id(shortcut), Some(3087170));
    assert_eq!(shortcut_item_id("[InternetShortcut]\nURL=vcc://vpm/addRepo?url=https://vpm.nadena.dev/vpm.json"), None);
    assert_eq!(shortcut_item_id("[InternetShortcut]\nURL=12345"), None);
}

#[test]
fn purchases_are_read_with_every_file_name_and_the_next_page_is_noticed() {
    let product = |id: u64, files: &[&str]| {
        let files: String = files.iter().map(|file| format!(r#"<div class="break-words"><div class="text-14">{file}</div></div>"#)).collect();
        format!(
            r#"<a href="https://booth.pm/ja/items/{id}"><img class="l-library-item-thumbnail" src="https://booth.pximg.net/i/1/a.jpg" /></a>
            <a href="https://booth.pm/ja/items/{id}"><div class="font-bold">Name</div></a><img alt="Shop &amp; Co" class="icon" /><div class="text-14 text-text-gray600">Shop</div>{files}"#
        )
    };
    let page = format!(
        r#"{}{}<a class="nav-item" href="/library?page=2">2</a><a href="/library?page=13">13</a>"#,
        product(11, &["Hair_v1.zip", "Hair &amp; Ribbon.zip"]),
        product(22, &[]),
    );

    let purchases = parse_purchases(&page, "https://example.com/page");

    let sold = |id, files: &[&str]| Purchase {
        id,
        name: "Name".into(),
        shop: "Shop & Co".into(),
        link: "https://example.com/page".into(),
        files: files.iter().map(|file| (*file).to_owned()).collect(),
    };
    assert_eq!(purchases, [sold(11, &["Hair_v1.zip", "Hair & Ribbon.zip"]), sold(22, &[])]);
    assert!(has_page(&page, 2) && has_page(&page, 13) && !has_page(&page, 3));
}

#[test]
fn orders_and_the_products_in_an_order_are_read_once_each() {
    let list = r#"<a href="/orders/12">x</a><a href="/orders/12">y</a><a href="/orders/9">z</a><a href="/orders?page=2">2</a>"#;
    assert_eq!(parse_orders(list), [9, 12]);
    assert!(has_page(list, 2));
    let order = r#"<a class="nav" href="https://shop.booth.pm/items/77">Hat</a><a class="nav" href="https://booth.pm/ja/items/78">Bag</a>
        <a class="recommended" href="https://booth.pm/ja/items/5">Other</a>"#;
    assert_eq!(parse_order_products(order), [77, 78]);
}
