use std::path::Path;

use anyhow::{Result, bail};
use comfy_table::Table;
use occtoo::{
    Client, Event, EventDelivery, EventDeliveryStatus, EventDestination, EventDestinationChanges,
    EventDestinationSettings, EventDestinationStatus, EventDestinationType, NewEventDestination,
};
use serde_json::Value;

use super::{DestinationsCommand, Format, emit, moment, terminal_width, text_line};
use crate::Endpoints;
use crate::commands::auth;
use crate::input::{confirmed, json_input};
use crate::output::{Output, print_json, short_time, table};

/// The most destinations that are read to find one by its name.
const NAME_LIMIT: usize = 1000;

pub(super) async fn run(command: DestinationsCommand, endpoints: &Endpoints) -> Result<()> {
    let client = auth::client(endpoints).await?;
    match command {
        DestinationsCommand::List { limit, output } => {
            let destinations = client.list_event_destinations(limit as usize).await?;
            match output {
                Some(Output::Json) => print_json(&destinations),
                _ => {
                    println!("{}", destinations_table(&destinations));
                    Ok(())
                }
            }
        }
        DestinationsCommand::Show {
            destination,
            output,
        } => {
            let id = destination_id(&client, &destination).await?;
            print_destination(&client.event_destination(&id).await?, output)
        }
        DestinationsCommand::Create { file, output } => {
            create(&client, file.as_deref(), output).await
        }
        DestinationsCommand::Edit {
            destination,
            file,
            output,
        } => {
            let from_json: Option<EventDestinationChanges> = json_input(file.as_deref())?;
            let id = destination_id(&client, &destination).await?;
            let changes = match from_json {
                Some(changes) => changes,
                None => prompt_changes(&client.event_destination(&id).await?)?,
            };
            let saved = client.update_event_destination(&id, &changes).await?;
            eprintln!("Saved event destination {}", saved.name);
            verification_hint(&saved);
            print_destination(&saved, output)
        }
        DestinationsCommand::Delete { destination, yes } => {
            let id = destination_id(&client, &destination).await?;
            let question =
                format!("Delete event destination `{destination}` and cancel its deliveries?");
            if !confirmed(&question, yes)? {
                eprintln!("Nothing deleted");
                return Ok(());
            }
            client.delete_event_destination(&id).await?;
            eprintln!("Deleted event destination {destination}");
            Ok(())
        }
        DestinationsCommand::Verify {
            destination,
            output,
        } => {
            let id = destination_id(&client, &destination).await?;
            let verified = client.verify_event_destination(&id).await?;
            eprintln!("Verified. {} now receives events.", verified.name);
            print_destination(&verified, output)
        }
        DestinationsCommand::Pause {
            destination,
            output,
        } => {
            let id = destination_id(&client, &destination).await?;
            let paused = client.pause_event_destination(&id).await?;
            eprintln!(
                "Paused {}. Its pending deliveries are cancelled.",
                paused.name
            );
            print_destination(&paused, output)
        }
        DestinationsCommand::Resume {
            destination,
            output,
        } => {
            let id = destination_id(&client, &destination).await?;
            let resumed = client.resume_event_destination(&id).await?;
            eprintln!("Resumed {}", resumed.name);
            print_destination(&resumed, output)
        }
        DestinationsCommand::Deliveries {
            destination,
            failed,
            limit,
            output,
        } => {
            let id = destination_id(&client, &destination).await?;
            let deliveries: Vec<EventDelivery> = client
                .list_event_deliveries(&id, limit as usize)
                .await?
                .into_iter()
                .filter(|delivery| !failed || has_failed(delivery))
                .collect();
            match output {
                Some(Output::Json) => print_json(&deliveries),
                _ => {
                    println!("{}", deliveries_table(&deliveries));
                    Ok(())
                }
            }
        }
        DestinationsCommand::Pull {
            destination,
            limit,
            visibility,
            worker,
            ack,
            output,
        } => {
            let id = destination_id(&client, &destination).await?;
            let lease = Lease {
                limit,
                visibility,
                worker: worker.as_deref(),
                ack,
            };
            pull(&client, &id, &lease, output).await
        }
        DestinationsCommand::Ack {
            destination,
            lease,
            generation,
            failed,
        } => {
            let id = destination_id(&client, &destination).await?;
            acknowledge(&client, &id, &lease, generation, !failed).await
        }
    }
}

/// The id of the destination that was named: the text itself when it is an id, or else the id
/// of the one destination with that name.
async fn destination_id(client: &Client, named: &str) -> Result<String> {
    if is_id(named) {
        return Ok(named.to_owned());
    }
    let destinations = client.list_event_destinations(NAME_LIMIT).await?;
    by_name(&destinations, named).map(|destination| destination.id.clone())
}

/// Whether `text` has the shape of a destination id: 8-4-4-4-12 hexadecimal digits.
fn is_id(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.iter().map(|group| group.len()).eq([8, 4, 4, 4, 12])
        && groups
            .iter()
            .all(|group| group.chars().all(|digit| digit.is_ascii_hexdigit()))
}

/// The one destination with this name, ignoring case.
fn by_name<'a>(destinations: &'a [EventDestination], name: &str) -> Result<&'a EventDestination> {
    let found: Vec<&EventDestination> = destinations
        .iter()
        .filter(|destination| destination.name.eq_ignore_ascii_case(name))
        .collect();
    match found.as_slice() {
        [destination] => Ok(destination),
        [] => bail!(
            "there is no event destination named `{name}`; \
             `occtoo events destinations list` shows them"
        ),
        several => bail!(
            "{} event destinations are named `{name}`; name one by its id: {}",
            several.len(),
            several
                .iter()
                .map(|destination| destination.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

async fn create(client: &Client, file: Option<&Path>, output: Option<Output>) -> Result<()> {
    let destination = match json_input::<NewEventDestination>(file)? {
        Some(destination) => destination,
        None => prompt_destination()?,
    };
    if destination.kind == EventDestinationType::Unknown {
        bail!("unknown destination type; see --help for the types");
    }
    let created = client.create_event_destination(&destination).await?;
    eprintln!(
        "Created event destination {}",
        created.event_destination.name
    );
    if created.signing_secret.is_some() {
        eprintln!("The signing secret is shown this once: store it now.");
    }
    verification_hint(&created.event_destination);
    match output {
        Some(Output::Json) => print_json(&created),
        _ => {
            let mut table = destination_table(&created.event_destination);
            if let Some(secret) = &created.signing_secret {
                table.add_row(vec!["Signing secret", secret.as_str()]);
            }
            println!("{table}");
            Ok(())
        }
    }
}

/// Says how to make a webhook that waits for verification receive events.
fn verification_hint(destination: &EventDestination) {
    if destination.status == EventDestinationStatus::PendingVerification {
        eprintln!(
            "It delivers nothing until its address is verified: \
             occtoo events destinations verify {}",
            destination.id
        );
    }
}

fn prompt_destination() -> Result<NewEventDestination> {
    cliclack::intro("Create an event destination")?;
    let name: String = cliclack::input("Name").interact()?;
    let kind = cliclack::select("How events reach it (cannot change later)")
        .item(
            EventDestinationType::Webhook,
            "Webhook",
            "posted to an HTTPS address",
        )
        .item(
            EventDestinationType::AzureStorageQueue,
            "Azure Storage queue",
            "",
        )
        .item(
            EventDestinationType::AzureServiceBus,
            "Azure Service Bus",
            "a queue or a topic",
        )
        .item(
            EventDestinationType::DurableConsumer,
            "Durable consumer",
            "your own workers take the events",
        )
        .interact()?;
    let filter: String = cliclack::input("Filter (every branch names a type)")
        .placeholder(r#"type eq "source.updated""#)
        .interact()?;
    let connection_string = || -> Result<Option<String>> {
        Ok(Some(cliclack::password("Connection string").interact()?))
    };
    let configuration = match kind {
        EventDestinationType::Webhook => Some(EventDestinationSettings {
            endpoint: Some(cliclack::input("HTTPS address").interact()?),
            ..EventDestinationSettings::default()
        }),
        EventDestinationType::AzureStorageQueue => Some(EventDestinationSettings {
            connection_string: connection_string()?,
            queue_name: Some(cliclack::input("Queue name").interact()?),
            ..EventDestinationSettings::default()
        }),
        EventDestinationType::AzureServiceBus => Some(EventDestinationSettings {
            connection_string: connection_string()?,
            entity_name: Some(cliclack::input("Queue or topic name").interact()?),
            ..EventDestinationSettings::default()
        }),
        EventDestinationType::DurableConsumer | EventDestinationType::Unknown => None,
    };
    Ok(NewEventDestination {
        name,
        kind,
        filter,
        configuration,
    })
}

fn prompt_changes(current: &EventDestination) -> Result<EventDestinationChanges> {
    cliclack::intro(format!("Edit event destination {}", current.name))?;
    let name: String = cliclack::input("Name")
        .default_input(&current.name)
        .interact()?;
    let filter: String = cliclack::input("Filter")
        .default_input(&current.filter)
        .interact()?;
    Ok(EventDestinationChanges {
        name: Some(name).filter(|name| *name != current.name),
        filter: Some(filter).filter(|filter| *filter != current.filter),
        configuration: None,
    })
}

/// Whether a delivery did not arrive: every attempt failed, or the last one so far did.
fn has_failed(delivery: &EventDelivery) -> bool {
    delivery.status == EventDeliveryStatus::DeadLettered
        || (delivery.status == EventDeliveryStatus::Pending && delivery.last_error.is_some())
}

fn print_destination(destination: &EventDestination, output: Option<Output>) -> Result<()> {
    match output {
        Some(Output::Json) => print_json(destination),
        _ => {
            println!("{}", destination_table(destination));
            Ok(())
        }
    }
}

fn destinations_table(destinations: &[EventDestination]) -> Table {
    let mut table = table(&["Name", "Type", "Status", "Target", "Id"]);
    table.add_rows(destinations.iter().map(|destination| {
        vec![
            destination.name.clone(),
            format!("{:?}", destination.kind),
            format!("{:?}", destination.status),
            destination.target.clone().unwrap_or_default(),
            destination.id.clone(),
        ]
    }));
    table
}

fn destination_table(destination: &EventDestination) -> Table {
    let rows = [
        ("Id", destination.id.clone()),
        ("Type", format!("{:?}", destination.kind)),
        ("Status", format!("{:?}", destination.status)),
        ("Filter", destination.filter.clone()),
        ("Target", destination.target.clone().unwrap_or_default()),
        (
            "Events after",
            destination
                .starts_after_sequence
                .clone()
                .unwrap_or_default(),
        ),
        ("Created (UTC)", short_time(&destination.created_at)),
        ("Updated (UTC)", short_time(&destination.updated_at)),
    ];
    let mut table = table(&["Event destination", &destination.name]);
    table.add_rows(
        rows.into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(label, value)| vec![label.to_owned(), value]),
    );
    table
}

fn deliveries_table(deliveries: &[EventDelivery]) -> Table {
    let mut table = table(&[
        "Created (UTC)",
        "Event",
        "Sequence",
        "Status",
        "Attempts",
        "Last answer",
    ]);
    table.add_rows(deliveries.iter().map(|delivery| {
        let answer = [
            delivery
                .last_response_status
                .map(|status| status.to_string()),
            delivery.last_error.clone(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
        vec![
            moment(Some(&delivery.created_at)),
            delivery.event_type.clone(),
            delivery.sequence.clone(),
            format!("{:?}", delivery.status),
            delivery.attempt_count.to_string(),
            answer,
        ]
    }));
    table
}

/// How `destinations pull` takes a batch.
struct Lease<'a> {
    limit: u32,
    visibility: u32,
    worker: Option<&'a str>,
    ack: bool,
}

async fn pull(client: &Client, id: &str, lease: &Lease<'_>, output: Format) -> Result<()> {
    let batch = client
        .pull_destination_events(id, lease.limit, lease.visibility, lease.worker)
        .await?;
    let Some(batch) = batch else {
        eprintln!("No new events.");
        return Ok(());
    };
    match output {
        Format::Json => print_json(&batch)?,
        Format::Text => {
            let width = terminal_width();
            for event in &batch.events {
                if !emit(&batch_line(event, width))? {
                    // Nobody read the events, so they are not acknowledged.
                    return Ok(());
                }
            }
        }
    }
    if lease.ack {
        return acknowledge(client, id, &batch.lease_id, batch.generation, true).await;
    }
    eprintln!(
        "{} event(s), handed out {} time(s). Acknowledge within {} seconds:\n  \
         occtoo events destinations ack {id} {} {}",
        batch.events.len(),
        batch.attempt,
        lease.visibility,
        batch.lease_id,
        batch.generation
    );
    Ok(())
}

/// An event of a batch on one line. One that is not a CloudEvent is printed as it came.
fn batch_line(event: &Value, width: Option<usize>) -> String {
    match serde_json::from_value::<Event>(event.clone()) {
        Ok(event) => text_line(&event, &moment(event.time.as_deref()), width),
        Err(_) => event.to_string(),
    }
}

async fn acknowledge(
    client: &Client,
    id: &str,
    lease_id: &str,
    generation: i32,
    handled: bool,
) -> Result<()> {
    let acknowledged = client
        .acknowledge_events(id, lease_id, generation, handled)
        .await?;
    match (acknowledged.status.as_str(), handled) {
        ("stale", _) => bail!(
            "the batch was no longer yours: it took longer than its visibility and was handed \
             out again. Nothing was acknowledged"
        ),
        (_, true) => eprintln!("Acknowledged."),
        (_, false) => eprintln!("Marked as failed. The batch will be handed out again."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destination(id: &str, name: &str) -> EventDestination {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": name,
            "type": "Webhook",
            "status": "Active",
            "filter": "type eq \"source.updated\"",
            "target": "https://example.test/hook",
            "startsAfterSequence": null,
            "createdAt": "2026-11-20T10:15:30Z",
            "updatedAt": "2026-11-20T10:15:30Z"
        }))
        .unwrap()
    }

    #[test]
    fn is_id_takes_only_the_shape_of_an_id() {
        assert!(is_id("0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a11"));
        assert!(!is_id("orders-hook"));
        assert!(!is_id("0b2a7c7e-58d1-4b7e-9f0e-0c7b1f6f2a1z"));
    }

    #[test]
    fn by_name_finds_one_ignoring_case_and_rejects_none_or_several() {
        let destinations = [
            destination("a", "Orders hook"),
            destination("b", "Queue"),
            destination("c", "queue"),
        ];
        assert_eq!(by_name(&destinations, "orders HOOK").unwrap().id, "a");
        assert!(by_name(&destinations, "missing").is_err());
        let several = by_name(&destinations, "Queue").unwrap_err().to_string();
        assert!(several.contains("b, c"), "{several}");
    }

    #[test]
    fn batch_line_event_that_is_not_a_cloud_event_is_printed_as_it_came() {
        assert_eq!(
            batch_line(&serde_json::json!({ "a": 1 }), None),
            r#"{"a":1}"#
        );
    }
}
