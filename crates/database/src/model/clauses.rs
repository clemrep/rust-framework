//! What each clause of a model query accepts: typed arguments, which the compiler checks against
//! the tables the query reads, and untyped ones, which it doesn't check.

use super::typed::{OrderBy, Predicate, Typed};
use super::{Column, Model, QueryTable, RelationCount};
use crate::db::typed::{
    AggOwn, AllGrouped, Cons, Facts, Fx, GroupName, Grouped, Has, NoAgg, Nullable, Nullify, OfColumn, TableFacts,
    Ungrouped, Unselected, Within,
};
use crate::db::{
    Builder, ColumnIn, Condition, Expr, Filter, GroupBy, GroupItem, GroupList, Having, JoinOn, JoinSource, OnCondition,
    Only, Order, OrderIn, Raw, RightJoinSource, Search, Source, sub,
};

impl<M: TableFacts, S, F: Facts, I> Filter<M, S, I> for Predicate<F>
where
    F::Tables: Within<S, I>,
    F::Agg: NoAgg,
{
}

impl<M: TableFacts, S, C: Filter<M, S, I>, I> Filter<M, S, I> for Option<C> {}

impl<M: TableFacts, S, GL, F: Facts, I, J, K> Having<M, S, Grouped<GL>, (I, J, K)> for Predicate<F>
where
    F::Tables: Within<S, I>,
    F::Bare: AllGrouped<GL, J>,
    Fx<F::Tables, F::Bare, F::Agg>: AggOwn<S, K>,
{
}

impl<M: TableFacts, S, F: Facts, I> OrderIn<M, S, Ungrouped, I> for OrderBy<F>
where
    F::Tables: Within<S, I>,
    F::Agg: NoAgg,
{
    fn __into_order(self) -> Order {
        self.order
    }
}

impl<M: TableFacts, S, GL, F: Facts, I, J, K> OrderIn<M, S, Grouped<GL>, (I, J, K)> for OrderBy<F>
where
    F::Tables: Within<S, I>,
    F::Bare: AllGrouped<GL, J>,
    Fx<F::Tables, F::Bare, F::Agg>: AggOwn<S, K>,
{
    fn __into_order(self) -> Order {
        self.order
    }
}

impl<M: TableFacts, S, Mo, N, T, C, I> OrderIn<M, S, Mo, I> for Column<N, T, C>
where
    OrderBy<OfColumn<N, C>>: OrderIn<M, S, Mo, I>,
{
    fn __into_order(self) -> Order {
        self.__expr().asc()
    }
}

impl<M: TableFacts, S, Mo, T, F, I> OrderIn<M, S, Mo, I> for Typed<T, F>
where
    OrderBy<F>: OrderIn<M, S, Mo, I>,
{
    fn __into_order(self) -> Order {
        self.expr.asc()
    }
}

/// The untyped arguments, which a model query takes without checking them.
macro_rules! unchecked {
    ($($type:ty),*) => { $(
        impl<M: TableFacts, S> Filter<M, S, ()> for $type {}
        impl<M: TableFacts, S, Mo> Having<M, S, Mo, ()> for $type {}

        impl<M: TableFacts, S> JoinOn<M, S, ()> for $type {
            fn __into_on(self) -> Condition {
                self.into()
            }
        }
    )* };
}

unchecked!(Condition, Expr, Raw, Search);

macro_rules! unchecked_orders {
    ($($type:ty),*) => { $(
        impl<M: TableFacts, S, Mo> OrderIn<M, S, Mo, ()> for $type {
            fn __into_order(self) -> Order {
                self.into()
            }
        }
    )* };
}

unchecked_orders!(Order, &str, String, Expr, Raw, Search);

impl<M: TableFacts, S, Mo, P, I> OrderIn<M, S, Mo, I> for RelationCount<P>
where
    OrderBy<P>: OrderIn<M, S, Mo, I>,
{
    fn __into_order(self) -> Order {
        self.into()
    }
}

macro_rules! named_sources {
    ($($type:ty),*) => { $(
        impl<M: TableFacts, S> JoinSource<M, S> for $type {
            type Inner = S;
            type Left = S;

            fn __into_source(self) -> Source {
                self.into()
            }
        }

        impl<M: TableFacts, S> RightJoinSource<M, S> for $type {
            type Right = S;
            type Selection<Se> = Se;
        }
    )* };
}

named_sources!(&str, String, Raw, Source);

impl<M: TableFacts, S, J: Model> JoinSource<M, S> for Builder<J> {
    type Inner = Cons<J, S>;
    type Left = Cons<Nullable<J>, S>;

    // A query with clauses of its own, such as a filter, joins as a derived table under the
    // table's name, which keeps the model's columns readable.
    fn __into_source(self) -> Source {
        if self.only_names_a_table() {
            self.select.from
        } else {
            sub(self.model_rows(), J::META.table)
        }
    }
}

impl<M: TableFacts, S: Nullify, J: Model> RightJoinSource<M, S> for Builder<J> {
    type Right = Cons<J, S::Out>;
    type Selection<Se> = Unselected;
}

impl<M, S, Mo, Se> Builder<M, S, Mo, Se> {
    /// Whether the query has no clause, so a join reads its table directly.
    pub(super) fn only_names_a_table(&self) -> bool {
        let select = &self.select;
        select.only_reads_from()
            && select.order_by.is_empty()
            && select.limit.is_none()
            && select.offset.is_none()
            && select.lock.is_none()
    }
}

impl<F> OnCondition for Predicate<F> {
    fn on(self) -> Condition {
        self.condition
    }
}

impl<M: TableFacts, S, F: Facts, I> JoinOn<M, S, I> for Predicate<F>
where
    F::Tables: Within<S, I>,
    F::Agg: NoAgg,
{
    fn __into_on(self) -> Condition {
        self.condition
    }
}

impl<M: TableFacts, S, G: GroupList<S, I>, I> GroupBy<M, S, Ungrouped, I> for G {
    type Mode = Grouped<G::List>;

    fn __into_groups(self) -> Vec<Expr> {
        let mut groups = Vec::new();
        self.push(&mut groups);
        groups
    }
}

impl<N, T, C: GroupName<N>, S: Has<N, I>, I> GroupItem<S, I> for Column<N, T, C> {
    type Item = C::Group;

    fn into_group(self) -> Expr {
        self.__expr()
    }
}

impl<M: TableFacts, N: QueryTable<M>, T, C> ColumnIn<M> for Column<N, T, C> {}
impl<M: TableFacts, T, F: Facts<Tables: Only<M>>> ColumnIn<M> for Typed<T, F> {}

impl<M, N: QueryTable<M>, T: Only<M>> Only<M> for Cons<N, T> {}

macro_rules! unchecked_columns {
    ($($type:ty),*) => { $(
        impl<M: TableFacts> ColumnIn<M> for $type {}
    )* };
}

unchecked_columns!(&str, String, &String, Expr, Raw);
