use std::fmt;

use serde::Deserializer;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use super::ManifestError;
use super::locations::{LocationBudget, MAX_LOCATION_NODES, MAX_MANIFEST_VALUES};

pub(super) fn read(text: &str) -> Result<Value, ManifestError> {
    let mut budget = Budget::default();
    let mut deserializer = serde_json::Deserializer::from_str(text);
    match (Budgeted { budget: &mut budget }).deserialize(&mut deserializer) {
        Ok(document) => {
            deserializer.end().map_err(ManifestError::Json)?;
            Ok(document)
        }
        Err(error) => Err(match budget.exhausted {
            Some(limit) => ManifestError::Budget(limit),
            None => ManifestError::Json(error),
        }),
    }
}

#[derive(Debug, Default)]
struct Budget {
    containers: usize,
    values: usize,
    exhausted: Option<LocationBudget>,
}

impl Budget {
    fn charge<E: de::Error>(&mut self, container: bool) -> Result<(), E> {
        self.values = self.values.saturating_add(1);
        if self.values > MAX_MANIFEST_VALUES {
            return Err(self.refuse(LocationBudget::Values));
        }
        if container {
            self.containers = self.containers.saturating_add(1);
            if self.containers > MAX_LOCATION_NODES {
                return Err(self.refuse(LocationBudget::Nodes));
            }
        }
        Ok(())
    }

    fn refuse<E: de::Error>(&mut self, limit: LocationBudget) -> E {
        self.exhausted = Some(limit);
        E::custom(limit)
    }
}

struct Budgeted<'a> {
    budget: &'a mut Budget,
}

impl<'de> DeserializeSeed<'de> for Budgeted<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(BudgetedVisitor { budget: self.budget })
    }
}

struct BudgetedVisitor<'a> {
    budget: &'a mut Budget,
}

impl<'de> Visitor<'de> for BudgetedVisitor<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Value, E> {
        self.budget.charge(false)?;
        Ok(Value::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> {
        self.budget.charge(false)?;
        Ok(Value::from(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> {
        self.budget.charge(false)?;
        Ok(Value::from(v))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        self.budget.charge(false)?;
        Ok(Value::from(v))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Value, E> {
        self.budget.charge(false)?;
        Ok(Value::String(v.to_owned()))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        self.budget.charge(false)?;
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        self.budget.charge(true)?;
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(Budgeted {
            budget: &mut *self.budget,
        })? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        self.budget.charge(true)?;
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(Budgeted {
                budget: &mut *self.budget,
            })?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}
