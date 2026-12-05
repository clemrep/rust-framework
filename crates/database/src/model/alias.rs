//! Another name for a model's table, which lets one query read the table twice.

use super::query::on;
use super::{Column, Model};
use crate::db::typed::{Aliased, Cons, GroupName, Nullable, Nullify, Own, Renamed, TableFacts, Ungrouped, Unselected};
use crate::db::{Builder, JoinSource, RightJoinSource, Source, sub};

/// Another name for the table of a model, which [`alias!`](crate::model::alias) declares.
///
/// A query that reads a table twice, as a join of a table with itself does, names one of the two
/// with an alias. The alias has the model's columns: `Manager::col(Employee::name)` is the `name`
/// column of the `employees` table that the query reads as `Manager`.
///
/// ```no_run
/// # use laravel::model::{self, model};
/// # #[model] pub struct Employee { pub id: i64, pub manager_id: Option<i64>, pub name: String }
/// model::alias!(pub Manager = Employee);
///
/// # async fn example() -> laravel::Result<()> {
/// let managed: Vec<(String, Option<String>)> = Employee::query()
///     .left_join(Manager::query(), Employee::manager_id.eq(Manager::col(Employee::id)))
///     .select((Employee::name, Manager::col(Employee::name)))
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
///
/// A query that doesn't join the alias can't read it:
///
/// ```compile_fail
/// # use laravel::model::{self, model};
/// # #[model] pub struct Employee { pub id: i64, pub manager_id: Option<i64>, pub name: String }
/// model::alias!(pub Manager = Employee);
///
/// let employees = Employee::query().filter(Manager::col(Employee::name).eq("Ada"));
/// ```
pub trait Alias: TableFacts {
    /// The model whose table it names.
    type Model: Model;
    /// The name that a query reads the table under.
    const NAME: &'static str;
}

/// The query of a model's rows under the name `A`.
///
/// It joins another query as a model's query does, and it is a subquery of its own, such as the
/// one [`exists`](crate::db::exists) takes. It returns no models, so it selects before it runs.
pub type AliasQuery<A> = Builder<A, Own<A>, Ungrouped, Unselected>;

#[doc(hidden)]
pub fn __alias_query<A: Alias>() -> AliasQuery<A> {
    let table = format!("{} as {}", A::Model::META.table, A::NAME);
    Builder::new(on::<A::Model>(), Source::from(table))
}

#[doc(hidden)]
pub const fn __alias_column<A: Alias, T, C>(column: Column<A::Model, T, C>) -> Column<A, T, Aliased<C>> {
    column.__aliased(A::NAME)
}

impl<A: Alias, C: GroupName<A::Model>> GroupName<A> for Aliased<C>
where
    C::Group: Renamed<A>,
{
    type Group = <C::Group as Renamed<A>>::Out;
}

impl<M: TableFacts, S, A: Alias> JoinSource<M, S> for AliasQuery<A> {
    type Inner = Cons<A, S>;
    type Left = Cons<Nullable<A>, S>;

    fn __into_source(self) -> Source {
        if self.only_names_a_table() {
            self.select.from
        } else {
            sub(self, A::NAME)
        }
    }
}

impl<M: TableFacts, S: Nullify, A: Alias> RightJoinSource<M, S> for AliasQuery<A> {
    type Right = Cons<A, S::Out>;
    type Selection<Se> = Unselected;
}

/// Declare another name for a model's table, as in `model::alias!(pub Manager = Employee);`.
///
/// The alias is a type with a `query()` and a `col(..)`, which [`Alias`] describes.
#[macro_export]
#[doc(hidden)]
macro_rules! __model_alias {
    ($(#[$attribute:meta])* $visibility:vis $name:ident = $model:ty) => {
        $(#[$attribute])*
        #[derive(Debug)]
        $visibility enum $name {}

        impl $crate::db::typed::TableFacts for $name {}

        impl $crate::model::Alias for $name {
            type Model = $model;
            const NAME: &'static str = ::core::stringify!($name);
        }

        impl $name {
            /// Start a query of the model's rows under this name, which another query joins.
            $visibility fn query() -> $crate::model::AliasQuery<Self> {
                $crate::model::__alias_query()
            }

            /// Returns the model's column, read under this name.
            $visibility const fn col<T, C>(
                column: $crate::model::Column<$model, T, C>,
            ) -> $crate::model::Column<Self, T, $crate::db::typed::Aliased<C>> {
                $crate::model::__alias_column(column)
            }
        }
    };
}
