//! The order of a list of transactions (server #1589, L132): the column whose header the person
//! pressed, and its direction. The server sorts (`GET /transactions`'s `sort` and `direction`);
//! the app never puts rows in order itself. The usual order, by date with the newest first, is
//! what the read answers without either.

/// A column a list of transactions sorts by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SortBy {
    #[default]
    Date,
    Payee,
    Category,
    Amount,
    Cleared,
}

impl SortBy {
    pub const ALL: [SortBy; 5] = [
        SortBy::Date,
        SortBy::Payee,
        SortBy::Category,
        SortBy::Amount,
        SortBy::Cleared,
    ];

    /// The server's `sort`.
    pub fn key(self) -> &'static str {
        match self {
            SortBy::Date => "date",
            SortBy::Payee => "payee",
            SortBy::Category => "category",
            SortBy::Amount => "amount",
            SortBy::Cleared => "cleared",
        }
    }

    /// The column's name, as its header says it (the cleared column's header is a ✓).
    pub fn label(self) -> &'static str {
        match self {
            SortBy::Date => "Date",
            SortBy::Payee => "Payee",
            SortBy::Category => "Category",
            SortBy::Amount => "Amount",
            SortBy::Cleared => "Cleared",
        }
    }

    /// The first press: the newest and the largest first, words A to Z, and what is not
    /// cleared first (the server ranks it lowest).
    fn first(self) -> Order {
        Order {
            by: self,
            ascending: matches!(self, SortBy::Payee | SortBy::Category | SortBy::Cleared),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Order {
    pub by: SortBy,
    pub ascending: bool,
}

impl Order {
    /// The order after `column`'s header is pressed: a second press reverses it.
    pub fn pressed(self, column: SortBy) -> Order {
        if self.by == column {
            Order {
                ascending: !self.ascending,
                ..self
            }
        } else {
            column.first()
        }
    }

    /// By date with the newest first, as every list opens.
    pub fn is_usual(self) -> bool {
        self == Order::default()
    }

    /// By date, either way: a row's balance is the one after the row before it.
    pub fn by_date(self) -> bool {
        self.by == SortBy::Date
    }

    /// What it adds to `GET /transactions`: nothing for the usual order.
    pub fn pairs(self) -> Vec<(String, String)> {
        if self.is_usual() {
            return Vec::new();
        }
        let direction = if self.ascending { "asc" } else { "desc" };
        vec![
            ("sort".into(), self.by.key().into()),
            ("direction".into(), direction.into()),
        ]
    }

    /// Said in the filters an agent hears of a view: nothing for the usual order.
    pub fn describe(self, filters: &mut serde_json::Map<String, serde_json::Value>) {
        for (k, v) in self.pairs() {
            filters.insert(k, v.into());
        }
    }

    /// The order an encoded query names; the usual one where it names none.
    pub fn parse(encoded: &str) -> Order {
        let mut by = None;
        let mut direction = None;
        for (k, v) in url::form_urlencoded::parse(encoded.as_bytes()) {
            match k.as_ref() {
                "sort" => by = SortBy::ALL.into_iter().find(|c| c.key() == v),
                "direction" => direction = Some(v == "asc"),
                _ => {}
            }
        }
        by.map_or_else(Order::default, |by| Order {
            by,
            // The server's default is descending.
            ascending: direction.unwrap_or(false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(o: Order) -> String {
        let pairs: Vec<String> = o.pairs().iter().map(|(k, v)| format!("{k}={v}")).collect();
        pairs.join("&")
    }

    #[test]
    fn the_first_press_reads_as_a_person_expects_and_the_second_reverses() {
        let usual = Order::default();
        for (column, first, second) in [
            (
                SortBy::Payee,
                "sort=payee&direction=asc",
                "sort=payee&direction=desc",
            ),
            (
                SortBy::Category,
                "sort=category&direction=asc",
                "sort=category&direction=desc",
            ),
            (
                SortBy::Amount,
                "sort=amount&direction=desc",
                "sort=amount&direction=asc",
            ),
            (
                SortBy::Cleared,
                "sort=cleared&direction=asc",
                "sort=cleared&direction=desc",
            ),
        ] {
            let once = usual.pressed(column);
            assert_eq!(sent(once), first);
            assert_eq!(sent(once.pressed(column)), second);
            assert_eq!(once.pressed(column).pressed(column), once);
            assert!(!once.by_date());
            // Date returns to the usual order, which sends nothing.
            assert!(once.pressed(SortBy::Date).is_usual());
        }
        assert_eq!(sent(usual), "", "the read of every release");
        let oldest = usual.pressed(SortBy::Date);
        assert_eq!(sent(oldest), "sort=date&direction=asc");
        assert!(oldest.by_date() && !oldest.is_usual());
    }

    #[test]
    fn a_query_carries_the_order() {
        for column in SortBy::ALL {
            let once = Order::default().pressed(column);
            for o in [once, once.pressed(column)] {
                assert_eq!(Order::parse(&format!("q=a%26b&{}", sent(o))), o);
            }
        }
        assert!(Order::parse("q=coffee").is_usual());
        assert!(Order::parse("sort=nothing&direction=asc").is_usual());
    }
}
