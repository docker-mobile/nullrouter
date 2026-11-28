//! The dashboard's component layer.
//!
//! These are shadcn/ui components in the sense that matters: **source this repository owns**.
//! Upstream shadcn ships Radix primitives wrapped in React and you copy the wrapper in; on Leptos
//! there is no Radix, so each component here is the equivalent wrapper over plain HTML elements,
//! ARIA attributes, and signal-driven state. Being in-tree is the point rather than an accident --
//! the alternative, a published component crate, is what the previous version used, and it cost
//! three things this version does not pay for:
//!
//! - **Utilities that were not in the stylesheet.** Tailwind scans source text for class names. A
//!   component crate's classes live in `~/.cargo/registry`, which the stylesheet had to reach
//!   through a five-level relative glob. That glob stopped resolving, so a fresh `npm run css`
//!   silently dropped every component utility and shipped a component set that rendered unstyled.
//!   With the components here, `@source "../src/**/*.rs"` already covers them.
//! - **Props shaped by someone else's abstractions.** `leptos-shadcn-input` stores its value in an
//!   internal signal seeded from a prop, so a panel that re-renders after a save cannot clear a
//!   field. These are controlled: the caller owns the signal.
//! - **A `Style` wrapper from `leptos-style` on every prop list**, and a `supports!` macro in the
//!   view syntax of one deprecates-on-sight era of Leptos.
//!
//! # Conventions
//!
//! Every component takes `#[prop(optional, into)] class: Option<String>` and appends it to its own
//! classes, so a call site can adjust spacing without forking the component. Variants are enums with
//! a `From<&str>` impl so both `variant=BadgeVariant::Outline` and `variant="outline"` compile.
//!
//! Nothing here fetches. A component that needs server data takes a `Hydrate` from its caller, which
//! keeps the "loading, loaded, or explaining itself" rule visible at the call site instead of hiding
//! it inside a spinner.

pub mod accordion;
pub mod alert;
pub mod alert_dialog;
pub mod avatar;
pub mod badge;
pub mod breadcrumb;
pub mod button;
pub mod button_group;
pub mod card;
pub mod chart;
pub mod collapsible;
pub mod command;
pub mod dialog;
pub mod field;
pub mod icon;
pub mod input;
pub mod input_group;
pub mod menu;
pub mod misc;
pub mod page;
pub mod pagination;
pub mod popover;
pub mod progress;
pub mod radio_group;
pub mod scroll_area;
pub mod sheet;
pub mod slider;
pub mod table;
pub mod tabs;
pub mod toast;
pub mod toggle;
pub mod tooltip;
pub mod typography;

pub use accordion::{Accordion, AccordionItem};
pub use alert::{Alert, AlertDescription, AlertTitle, AlertVariant};
pub use alert_dialog::AlertDialog;
pub use avatar::{Avatar, AvatarSize};
pub use badge::{Badge, BadgeVariant};
pub use breadcrumb::{Breadcrumb, Crumb};
pub use button::{Button, ButtonSize, ButtonVariant, button_class};
pub use button_group::{ButtonGroup, ButtonGroupOrientation, ButtonGroupSeparator};
pub use card::{Card, CardContent, CardDescription, CardFooter, CardHeader, CardTitle};
pub use chart::{BarChart, ChartDatum, ChartTone};
pub use collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger};
pub use command::{CommandItem, CommandPalette};
pub use dialog::{
    Dialog, DialogClose, DialogContent, DialogDescription, DialogDismiss, DialogFooter,
    DialogHeader, DialogTitle, DialogTrigger,
};
pub use field::{Checkbox, Field, FieldDescription, FieldLabel, Select, Switch, Textarea};
pub use icon::{Icon, IconName};
// The older glyph-plus-button wrapper keeps its old name for any in-tree caller; the new registry
// primitive is the compound `InputGroup` below.
pub use input::{Input, InputGroup as GlyphInputGroup};
pub use input_group::{
    InputGroup, InputGroupAddon, InputGroupAddonAlign, InputGroupInput, InputGroupText,
};
pub use menu::{Menu, MenuItem, MenuLabel, MenuSeparator, MenuTriggerVariant};
pub use misc::{
    ConnectionDot, EmptyState, ErrorNote, Kbd, KeyHint, Mono, RelativeTime, Separator, Skeleton,
    Spinner, StatusDot, StatusTone,
};
pub use page::{PageActions, PageBody, PageHeader, Panel, PanelError, PanelSkeleton};
pub use pagination::Pagination;
pub use popover::{Popover, PopoverAlign};
pub use progress::Progress;
pub use radio_group::{RadioGroup, RadioOption};
pub use scroll_area::ScrollArea;
pub use sheet::{Sheet, SheetSide};
pub use slider::Slider;
pub use table::{Table, TableCell, TableEmpty, TableFrame, TableHead, TableHeaderCell, TableRow};
pub use tabs::{TabContent, Tabs};
pub use toast::{Toast, ToastHost, ToastTone, Toasts, global_toasts, provide_toasts, use_toasts};
pub use toggle::Toggle;
pub use tooltip::{Tooltip, TooltipSide};
pub use typography::{Heading, HeadingLevel, InlineCode, Text, TextTone};
