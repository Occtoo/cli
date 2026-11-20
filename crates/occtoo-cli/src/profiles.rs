use std::collections::BTreeMap;

use occtoo::{EntryValue, PropertyType, SourceEntry};
use serde::Serialize;
use serde_json::Value;

const MARKER: &str = "Demo data from the Occtoo CLI";

/// How many entries each source of a profile gets, by source id.
pub type Counts = BTreeMap<&'static str, usize>;

/// A kind of Occtoo customer: the sources it would have and what their entries look like.
#[derive(Serialize)]
pub struct Profile {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub sources: &'static [SourceSpec],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub default_entries: usize,
    pub properties: &'static [PropertySpec],
    /// Start of every entry id: `product` gives `product-00001`.
    #[serde(skip)]
    entry_prefix: &'static str,
    /// The values of the entry with this number, given the size of every source.
    #[serde(skip)]
    values: fn(usize, &Counts) -> Vec<EntryValue>,
}

#[derive(Serialize)]
pub struct PropertySpec {
    pub id: &'static str,
    pub name: &'static str,
    #[serde(rename = "type")]
    pub kind: PropertyType,
}

pub const PROFILES: &[Profile] = &[
    Profile {
        id: "ecommerce",
        name: "Online store",
        description: "A fashion and home retailer: products, their variants, prices and stock",
        sources: &[
            SourceSpec {
                id: "demoProducts",
                name: "Demo products",
                default_entries: 200,
                properties: &[
                    property("name", "Name", PropertyType::LocalizedText),
                    property("brand", "Brand", PropertyType::Text),
                    property("category", "Category", PropertyType::Text),
                    property("material", "Material", PropertyType::Text),
                    property("tags", "Tags", PropertyType::List),
                    property("active", "Active", PropertyType::Boolean),
                    property("launchedAt", "Launched at", PropertyType::Timestamp),
                ],
                entry_prefix: "product",
                values: product,
            },
            SourceSpec {
                id: "demoVariants",
                name: "Demo variants",
                default_entries: 800,
                properties: &[
                    property("productId", "Product id", PropertyType::Text),
                    property("color", "Color", PropertyType::Text),
                    property("size", "Size", PropertyType::Text),
                    property("ean", "EAN", PropertyType::Text),
                    property("weightGrams", "Weight (g)", PropertyType::Integer),
                ],
                entry_prefix: "variant",
                values: variant,
            },
            SourceSpec {
                id: "demoPrices",
                name: "Demo prices",
                default_entries: 1600,
                properties: &[
                    property("variantId", "Variant id", PropertyType::Text),
                    property("currency", "Currency", PropertyType::Text),
                    property("amount", "Amount", PropertyType::Decimal),
                    property("onSale", "On sale", PropertyType::Boolean),
                    property("validFrom", "Valid from", PropertyType::Timestamp),
                ],
                entry_prefix: "price",
                values: price,
            },
            SourceSpec {
                id: "demoStock",
                name: "Demo stock",
                default_entries: 800,
                properties: &[
                    property("variantId", "Variant id", PropertyType::Text),
                    property("warehouse", "Warehouse", PropertyType::Text),
                    property("quantity", "Quantity", PropertyType::Integer),
                    property("updatedAt", "Updated at", PropertyType::Timestamp),
                ],
                entry_prefix: "stock",
                values: stock,
            },
        ],
    },
    Profile {
        id: "marketing",
        name: "Marketing team",
        description: "Customers, the campaigns sent to them and the orders that followed",
        sources: &[
            SourceSpec {
                id: "demoCustomers",
                name: "Demo customers",
                default_entries: 500,
                properties: &[
                    property("email", "Email", PropertyType::Text),
                    property("firstName", "First name", PropertyType::Text),
                    property("lastName", "Last name", PropertyType::Text),
                    property("city", "City", PropertyType::Text),
                    property("country", "Country", PropertyType::Text),
                    property("language", "Language", PropertyType::Text),
                    property("interests", "Interests", PropertyType::List),
                    property("loyaltyTier", "Loyalty tier", PropertyType::Text),
                    property("newsletter", "Newsletter", PropertyType::Boolean),
                    property("signedUpAt", "Signed up at", PropertyType::Timestamp),
                ],
                entry_prefix: "customer",
                values: customer,
            },
            SourceSpec {
                id: "demoCampaigns",
                name: "Demo campaigns",
                default_entries: 20,
                properties: &[
                    property("name", "Name", PropertyType::Text),
                    property("channel", "Channel", PropertyType::Text),
                    property("audience", "Audience", PropertyType::List),
                    property("budget", "Budget", PropertyType::Decimal),
                    property("startsAt", "Starts at", PropertyType::Timestamp),
                    property("endsAt", "Ends at", PropertyType::Timestamp),
                ],
                entry_prefix: "campaign",
                values: campaign,
            },
            SourceSpec {
                id: "demoOrders",
                name: "Demo orders",
                default_entries: 1500,
                properties: &[
                    property("customerId", "Customer id", PropertyType::Text),
                    property("campaignId", "Campaign id", PropertyType::Text),
                    property("status", "Status", PropertyType::Text),
                    property("channel", "Channel", PropertyType::Text),
                    property("itemCount", "Item count", PropertyType::Integer),
                    property("total", "Total", PropertyType::Decimal),
                    property("currency", "Currency", PropertyType::Text),
                    property("orderedAt", "Ordered at", PropertyType::Timestamp),
                ],
                entry_prefix: "order",
                values: order,
            },
        ],
    },
];

const BRANDS: &[&str] = &[
    "Nordvik",
    "Fjellborg",
    "Aurelia",
    "Kestrel & Co",
    "Lumen",
    "Tallgrass",
    "Brightwater",
    "Oakline",
];
const STYLES: &[&str] = &[
    "Classic",
    "Essential",
    "Heritage",
    "Everyday",
    "Premium",
    "Lightweight",
    "Recycled",
    "Organic",
];
/// English name, Swedish name, category, material, typical price in EUR.
const PRODUCT_KINDS: &[(&str, &str, &str, &str, usize)] = &[
    ("Wool Sweater", "Ulltröja", "Clothing", "Merino wool", 89),
    (
        "Rain Jacket",
        "Regnjacka",
        "Clothing",
        "Recycled polyester",
        149,
    ),
    ("Linen Shirt", "Linneskjorta", "Clothing", "Linen", 69),
    ("Chino Trousers", "Chinos", "Clothing", "Organic cotton", 79),
    (
        "Running Shoes",
        "Löparskor",
        "Footwear",
        "Recycled mesh",
        129,
    ),
    (
        "Leather Boots",
        "Läderkängor",
        "Footwear",
        "Full-grain leather",
        189,
    ),
    (
        "Canvas Sneakers",
        "Canvassneakers",
        "Footwear",
        "Canvas",
        59,
    ),
    ("Backpack", "Ryggsäck", "Accessories", "Recycled nylon", 99),
    ("Beanie", "Mössa", "Accessories", "Merino wool", 25),
    (
        "Leather Belt",
        "Läderbälte",
        "Accessories",
        "Full-grain leather",
        45,
    ),
    ("Desk Lamp", "Skrivbordslampa", "Home", "Brushed steel", 75),
    ("Throw Blanket", "Pläd", "Home", "Lambswool", 55),
    ("Ceramic Mug", "Keramikmugg", "Home", "Stoneware", 15),
    (
        "Water Bottle",
        "Vattenflaska",
        "Outdoor",
        "Stainless steel",
        29,
    ),
    ("Camping Stove", "Stormkök", "Outdoor", "Aluminium", 119),
    ("Sleeping Bag", "Sovsäck", "Outdoor", "Recycled down", 159),
];
const TAGS: &[&str] = &[
    "new",
    "bestseller",
    "sustainable",
    "limited",
    "gift",
    "outlet",
];
const COLORS: &[&str] = &[
    "Black", "Navy", "Forest", "Sand", "Charcoal", "Rust", "Cream", "Olive",
];
const CLOTHING_SIZES: &[&str] = &["XS", "S", "M", "L", "XL"];
const SHOE_SIZES: &[&str] = &["38", "39", "40", "41", "42", "43", "44", "45"];
/// Currency and how many of it one EUR buys.
const CURRENCIES: &[(&str, usize)] = &[("EUR", 1), ("SEK", 11), ("NOK", 12), ("DKK", 7)];
const WAREHOUSES: &[&str] = &["Stockholm", "Hamburg", "Rotterdam"];
const FIRST_NAMES: &[&str] = &[
    "Emma", "Liam", "Olivia", "Noah", "Astrid", "Erik", "Freja", "Oscar", "Maja", "Lucas", "Sofia",
    "Hugo", "Ingrid", "Felix", "Clara", "Anton", "Lea", "Jonas", "Nora", "Max",
];
const LAST_NAMES: &[&str] = &[
    "Andersson",
    "Johansson",
    "Nilsson",
    "Larsen",
    "Hansen",
    "Berg",
    "Lindqvist",
    "Virtanen",
    "Schmidt",
    "Weber",
    "Jansen",
    "Smith",
    "Taylor",
    "Martin",
    "Dubois",
    "Garcia",
    "Lopez",
    "Novak",
    "Olsen",
    "Meyer",
];
/// City, country code, language.
const PLACES: &[(&str, &str, &str)] = &[
    ("Stockholm", "SE", "sv"),
    ("Gothenburg", "SE", "sv"),
    ("Oslo", "NO", "no"),
    ("Copenhagen", "DK", "da"),
    ("Helsinki", "FI", "fi"),
    ("Berlin", "DE", "de"),
    ("Hamburg", "DE", "de"),
    ("Amsterdam", "NL", "nl"),
    ("London", "GB", "en"),
    ("Manchester", "GB", "en"),
    ("Paris", "FR", "fr"),
    ("Madrid", "ES", "es"),
];
const INTERESTS: &[&str] = &[
    "Clothing",
    "Footwear",
    "Accessories",
    "Home",
    "Outdoor",
    "Sale",
];
const LOYALTY_TIERS: &[&str] = &["None", "None", "Bronze", "Bronze", "Silver", "Gold"];
/// Theme and the month it runs in.
const CAMPAIGN_THEMES: &[(&str, usize)] = &[
    ("New Year Reset", 1),
    ("Spring Sale", 4),
    ("Member Days", 5),
    ("Summer Launch", 6),
    ("Back to School", 8),
    ("Outlet Weekend", 9),
    ("Black Week", 11),
    ("Holiday Gift Guide", 12),
];
const CAMPAIGN_CHANNELS: &[&str] = &["Email", "Paid social", "Search", "Display", "SMS"];
const ORDER_STATUSES: &[&str] = &[
    "Delivered",
    "Delivered",
    "Delivered",
    "Shipped",
    "Processing",
    "Returned",
    "Cancelled",
];
const ORDER_CHANNELS: &[&str] = &["Web", "Web", "App", "Store"];

/// The profile with this id.
pub fn profile(id: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|profile| profile.id == id)
}

/// The description that marks a source as demo data and records how many entries it was given.
pub fn description(profile: &Profile, entries: usize) -> String {
    format!("{MARKER}: profile {}, {entries} entries", profile.id)
}

/// How many entries a source was given, read back from its description. `None` when the source
/// is not demo data.
pub fn seeded_entries(description: &str) -> Option<usize> {
    description
        .strip_prefix(MARKER)?
        .split_whitespace()
        .rev()
        .nth(1)?
        .parse()
        .ok()
}

/// The id of the entry with this number, counted from 1.
pub fn entry_id(spec: &SourceSpec, number: usize) -> String {
    numbered(spec.entry_prefix, number)
}

/// The entry with this number, counted from 1. The same number always gives the same entry.
pub fn entry(spec: &SourceSpec, number: usize, counts: &Counts) -> SourceEntry {
    SourceEntry {
        id: entry_id(spec, number),
        properties: (spec.values)(number, counts),
    }
}

const fn property(id: &'static str, name: &'static str, kind: PropertyType) -> PropertySpec {
    PropertySpec { id, name, kind }
}

fn product(number: usize, _: &Counts) -> Vec<EntryValue> {
    let (english, swedish, category, material, _) = product_kind(number);
    let brand = pick(number, 1, BRANDS);
    let style = pick(number, 2, STYLES);
    vec![
        localized("name", "en", format!("{brand} {style} {english}")),
        localized("name", "sv", format!("{brand} {style} {swedish}")),
        value("brand", brand),
        value("category", category),
        value("material", material),
        value("tags", some_of(number, 4, TAGS)),
        value("active", roll(number, 5, 10) > 0),
        value("launchedAt", timestamp(number, 6)),
    ]
}

fn variant(number: usize, counts: &Counts) -> Vec<EntryValue> {
    let product = related(number, counts, "demoProducts");
    let size = match product_kind(product).2 {
        "Clothing" => pick(number, 1, CLOTHING_SIZES),
        "Footwear" => pick(number, 1, SHOE_SIZES),
        _ => "One size",
    };
    vec![
        value("productId", numbered("product", product)),
        value("color", pick(number, 2, COLORS)),
        value("size", size),
        value("ean", ean(number)),
        value("weightGrams", 100 + roll(number, 3, 1900)),
    ]
}

/// One price per variant and currency: the first lap over the variants is in EUR, the next in SEK.
fn price(number: usize, counts: &Counts) -> Vec<EntryValue> {
    let variant = related(number, counts, "demoVariants");
    let product = related(variant, counts, "demoProducts");
    let (currency, rate) = pick_at(lap(number, counts, "demoVariants"), CURRENCIES);
    let on_sale = roll(variant, 1, 5) == 0;
    let percent = if on_sale {
        70
    } else {
        90 + roll(product, 2, 30)
    };
    let whole = product_kind(product).4 * rate * percent / 100;
    vec![
        value("variantId", numbered("variant", variant)),
        value("currency", currency),
        value("amount", whole as f64 + 0.99),
        value("onSale", on_sale),
        value("validFrom", timestamp(number, 3)),
    ]
}

/// One stock level per variant and warehouse.
fn stock(number: usize, counts: &Counts) -> Vec<EntryValue> {
    let quantity = match roll(number, 1, 10) {
        0 => 0,
        _ => roll(number, 2, 250),
    };
    vec![
        value(
            "variantId",
            numbered("variant", related(number, counts, "demoVariants")),
        ),
        value(
            "warehouse",
            pick_at(lap(number, counts, "demoVariants"), WAREHOUSES),
        ),
        value("quantity", quantity),
        value("updatedAt", timestamp(number, 4)),
    ]
}

fn customer(number: usize, _: &Counts) -> Vec<EntryValue> {
    let first_name = pick(number, 1, FIRST_NAMES);
    let last_name = pick(number, 2, LAST_NAMES);
    let (city, country, language) = pick(number, 3, PLACES);
    let email = format!("{first_name}.{last_name}{number}@example.com").to_lowercase();
    vec![
        value("email", email),
        value("firstName", first_name),
        value("lastName", last_name),
        value("city", city),
        value("country", country),
        value("language", language),
        value("interests", some_of(number, 4, INTERESTS)),
        value("loyaltyTier", pick(number, 5, LOYALTY_TIERS)),
        value("newsletter", roll(number, 6, 3) > 0),
        value("signedUpAt", timestamp(number, 7)),
    ]
}

fn campaign(number: usize, _: &Counts) -> Vec<EntryValue> {
    let (theme, month) = pick(number, 1, CAMPAIGN_THEMES);
    let day = 1 + roll(number, 2, 14);
    let year = 2025 + roll(number, 3, 2);
    vec![
        value("name", format!("{theme} {year}")),
        value("channel", pick(number, 5, CAMPAIGN_CHANNELS)),
        value("audience", some_of(number, 6, INTERESTS)),
        value("budget", (5 + roll(number, 7, 95)) as f64 * 1000.0),
        value("startsAt", format!("{year}-{month:02}-{day:02}T08:00:00Z")),
        value(
            "endsAt",
            format!("{year}-{month:02}-{:02}T22:00:00Z", day + 14),
        ),
    ]
}

/// Two orders in five follow a campaign; the others carry no campaign id.
fn order(number: usize, counts: &Counts) -> Vec<EntryValue> {
    let customer = 1 + roll(number, 1, counts.get("demoCustomers").copied().unwrap_or(0));
    let campaign = (roll(number, 2, 5) < 2)
        .then(|| 1 + roll(number, 3, counts.get("demoCampaigns").copied().unwrap_or(0)));
    let items = 1 + roll(number, 4, 5);
    let (currency, rate) = pick(number, 5, CURRENCIES);
    let total = items * rate * (15 + roll(number, 6, 120));
    [
        Some(value("customerId", numbered("customer", customer))),
        campaign.map(|campaign| value("campaignId", numbered("campaign", campaign))),
        Some(value("status", pick(number, 7, ORDER_STATUSES))),
        Some(value("channel", pick(number, 8, ORDER_CHANNELS))),
        Some(value("itemCount", items)),
        Some(value("total", total as f64 + 0.5)),
        Some(value("currency", currency)),
        Some(value("orderedAt", timestamp(number, 9))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn product_kind(
    product: usize,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    usize,
) {
    pick(product, 0, PRODUCT_KINDS)
}

fn value(id: &str, value: impl Into<Value>) -> EntryValue {
    EntryValue {
        id: id.to_owned(),
        value: value.into(),
        language: None,
    }
}

fn localized(id: &str, language: &str, text: String) -> EntryValue {
    EntryValue {
        id: id.to_owned(),
        value: text.into(),
        language: Some(language.to_owned()),
    }
}

fn numbered(prefix: &str, number: usize) -> String {
    format!("{prefix}-{number:05}")
}

/// A number below `bound` that is always the same for the same entry and field, so entries can
/// be made in any order and come out the same on every run.
fn roll(entry: usize, field: u64, bound: usize) -> usize {
    fastrand::Rng::with_seed(((entry as u64) << 16) | field).usize(..bound.max(1))
}

fn pick<T: Copy + Default>(entry: usize, field: u64, options: &[T]) -> T {
    pick_at(roll(entry, field, options.len()), options)
}

/// The option at `position`, starting over when the options run out.
fn pick_at<T: Copy + Default>(position: usize, options: &[T]) -> T {
    options
        .iter()
        .cycle()
        .nth(position)
        .copied()
        .unwrap_or_default()
}

/// One to three of the options, without repeats.
fn some_of(entry: usize, field: u64, options: &[&'static str]) -> Vec<&'static str> {
    let first = roll(entry, field, options.len());
    let count = 1 + roll(entry, field + 100, 3);
    options
        .iter()
        .cycle()
        .skip(first)
        .take(count.min(options.len()))
        .copied()
        .collect()
}

/// The entry of `source` that entry `number` of another source belongs to. Entries are dealt out
/// evenly, so every reference points at an entry that exists.
fn related(number: usize, counts: &Counts, source: &str) -> usize {
    1 + number.saturating_sub(1) % counts.get(source).copied().unwrap_or(0).max(1)
}

/// How many times entry `number` has gone around all entries of `source`.
fn lap(number: usize, counts: &Counts, source: &str) -> usize {
    number.saturating_sub(1) / counts.get(source).copied().unwrap_or(0).max(1)
}

/// A moment in 2025 or 2026, as an RFC 3339 timestamp.
fn timestamp(entry: usize, field: u64) -> String {
    let month = roll(entry, field, 22);
    format!(
        "{}-{:02}-{:02}T{:02}:{:02}:00Z",
        2025 + month / 12,
        1 + month % 12,
        1 + roll(entry, field + 100, 28),
        roll(entry, field + 200, 24),
        roll(entry, field + 300, 60),
    )
}

/// An EAN-13 barcode in a Swedish number range, with a valid check digit.
fn ean(number: usize) -> String {
    let digits = format!("7350{:08}", number % 100_000_000);
    format!("{digits}{}", check_digit(&digits))
}

fn check_digit(digits: &str) -> u32 {
    let sum: u32 = digits
        .chars()
        .filter_map(|digit| digit.to_digit(10))
        .zip([1, 3].into_iter().cycle())
        .map(|(digit, weight)| digit * weight)
        .sum();
    (10 - sum % 10) % 10
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(profile: &Profile) -> Counts {
        profile
            .sources
            .iter()
            .map(|spec| (spec.id, spec.default_entries))
            .collect()
    }

    fn fits(kind: PropertyType, value: &EntryValue) -> bool {
        let localized = value.language.is_some();
        match kind {
            PropertyType::LocalizedText => localized && value.value.is_string(),
            PropertyType::Text | PropertyType::Timestamp => !localized && value.value.is_string(),
            PropertyType::List => !localized && value.value.is_array(),
            PropertyType::Boolean => value.value.is_boolean(),
            PropertyType::Integer => value.value.is_u64(),
            PropertyType::Decimal => value.value.is_number(),
            _ => false,
        }
    }

    #[test]
    fn entry_every_value_fits_a_declared_property() {
        for profile in PROFILES {
            let counts = counts(profile);
            for spec in profile.sources {
                for number in 1..=200 {
                    for value in entry(spec, number, &counts).properties {
                        let declared = spec
                            .properties
                            .iter()
                            .find(|property| property.id == value.id);
                        assert!(
                            declared.is_some_and(|property| fits(property.kind, &value)),
                            "{} {}",
                            spec.id,
                            value.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn entry_same_number_gives_the_same_entry() {
        let profile = profile("ecommerce").unwrap();
        let spec = &profile.sources[0];
        let first = serde_json::to_string(&entry(spec, 7, &counts(profile))).unwrap();
        let second = serde_json::to_string(&entry(spec, 7, &counts(profile))).unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn variant_always_points_at_an_existing_product() {
        let counts = Counts::from([("demoProducts", 3), ("demoVariants", 10)]);
        let products: Vec<Value> = (1..=10)
            .filter_map(|number| variant(number, &counts).into_iter().next())
            .map(|value| value.value)
            .collect();
        assert_eq!(products[0], "product-00001");
        assert_eq!(products[2], "product-00003");
        assert_eq!(products[3], "product-00001");
    }

    #[test]
    fn price_second_lap_over_the_variants_changes_currency() {
        let counts = Counts::from([("demoProducts", 2), ("demoVariants", 4)]);
        let currency = |number| price(number, &counts)[1].value.clone();
        assert_eq!(currency(4), "EUR");
        assert_eq!(currency(5), "SEK");
        assert_eq!(price(5, &counts)[0].value, "variant-00001");
    }

    #[test]
    fn seeded_entries_reads_back_what_description_wrote() {
        let profile = profile("marketing").unwrap();
        assert_eq!(seeded_entries(&description(profile, 1500)), Some(1500));
    }

    #[test]
    fn seeded_entries_other_description_is_not_demo_data() {
        assert_eq!(seeded_entries("All products, 200 entries"), None);
    }

    #[test]
    fn check_digit_matches_a_known_barcode() {
        assert_eq!(check_digit("400638133393"), 1);
    }
}
