import { VariantSkin } from "../variant-skin.js";
import {
  KitLayout,
  useGuiKitLayout,
  type GuiKitLayoutProps,
  LAYOUT_COLUMN,
  LAYOUT_ROW,
  LAYOUT_STACK,
  Row,
} from "../layout.js";

import { useEntityId } from "../../scope/identity.js";
/**
 * A data grid: a composition, not a control. A header row of small accent
 * labels, with the sort marker after one of them, then data rows of the row
 * height in body text, numbers aligned to the end of their cells, and a
 * footer line such as a row count. Quiet lines separate the columns and the
 * rows, so the data reads first. The default grid has no frame or top line of its
 * own: in a panel, the header's division runs along its top.
 *
 * Each data row is a docked Button that paints nothing at rest: pressing it
 * calls `onRowPress` with its key, a context request on it (a secondary press,
 * the Menu key or Shift+F10) calls `onRowContextMenu` with its key and the
 * request, such as a context menu's opener, hover and focus light its square
 * edge, and
 * the selected row, which the application names, shows the row tint with the
 * accent bar in the gutter before the first column. Rows are Tab stops unless
 * `focusableRows` is false, as a grid driven by a group would want. A focused
 * cell is the focus edge on the cell's lines, and an editing cell holds a
 * text input that takes focus when it appears and reports Enter through
 * `onCellEdit`; both are the application's choice.
 *
 * The body holds every row, scrolls them in the grid's height when `scroll`
 * is set, its ScrollView handle given through `scrollRef` so the application
 * can scroll a row into view, or, given `rowCount` and `row`, realises only
 * the visible rows of a
 * virtual list; scrolling bodies keep the scroll bar in a column of its own
 * after the last column, and need a bounded height from `layout` or their
 * container. Without rows the body shows the empty state.
 */
import {
  createContext,
  memo,
  useCallback,
  useContext,
  useMemo,
  type ReactNode,
} from "react";
import { PresentationGate, Children, Entity } from "../../components.js";
import { Button, TextInput } from "../../gui/controls.js";
import { Style, Behavior, Font, Layout, Text } from "../../gui/components.js";
import { ScrollView, VirtualList } from "../../gui/scroll.js";
import { Skin } from "../../gui/theme.js";
import type { GuiContextMenuEvent } from "../../gui/callbacks.js";
import type { GuiControlHandle, GuiControlRef } from "../../gui/control-ref.js";
import { EmptyState } from "../feedback/empty-state.js";
import { usePanelSurface } from "./panel.js";
import { useGuiKit, type GuiKitScope } from "../kit.js";

import { Separator } from "../separator.js";
import { Icon, TextLine, TextLineFrame } from "../text.js";

export interface DataGridColumn {
  readonly key: string;
  readonly title: string;
  /**
   * Logical width between the column's lines; a column without a
   * width shares the rest by `flex`, 1 by default.
   */
  readonly width?: number;
  readonly flex?: number;
  /** Numbers align to the end of their cells; titles always start theirs. */
  readonly align?: "start" | "end";
}

export interface DataGridRow {
  readonly key: string;
  /** Cell text by column key. */
  readonly cells: Readonly<Record<string, string>>;
}

export interface DataGridCell {
  readonly row: string;
  readonly column: string;
}

export interface DataGridSort {
  readonly column: string;
  readonly direction: "ascending" | "descending";
}

interface DataGridCommonProps extends GuiKitLayoutProps {
  /** Nonnegative layer offset applied once at this component root; zero inherits. */
  readonly layer?: number;
  readonly id?: string;
  readonly columns: readonly DataGridColumn[];
  readonly sort?: DataGridSort;
  /** Key of the selected row. */
  readonly selected?: string;
  readonly focusedCell?: DataGridCell;
  readonly editingCell?: DataGridCell;
  readonly onRowPress?: (key: string) => void;
  /** A context request on a row: its key and the request. */
  readonly onRowContextMenu?: (key: string, event: GuiContextMenuEvent) => void;
  /** Enter in the editing cell's text input, with its text. */
  readonly onCellEdit?: (cell: DataGridCell, text: string) => void;
  /** Rows are Tab stops; true by default. */
  readonly focusableRows?: boolean;
  /** One line of small text after the table, such as `1-3 of 9`. */
  readonly footer?: string;
  /** The empty body's message; No records by default. */
  readonly emptyText?: string;
}

/** Every row, held in the body or, with `scroll`, scrolled in it. */
interface DataGridRowsProps {
  readonly rows: readonly DataGridRow[];
  readonly scroll?: boolean;
  /** The scrolling body's ScrollView handle, such as to scroll a row into view. */
  readonly scrollRef?: GuiControlRef;
}

/** `rowCount` rows of which only the visible ones are declared. */
interface DataGridVirtualProps {
  readonly rowCount: number;
  readonly row: (index: number) => DataGridRow;
}

export type DataGridProps = DataGridCommonProps &
  (DataGridRowsProps | DataGridVirtualProps);

/** Space between a header label and its sort marker. */
const SORT_GAP_INSETS = 1 / 4;

/** Layout fields that size a column by its width or flex. */
function columnSize(column: DataGridColumn) {
  return column.width === undefined
    ? { flex: column.flex ?? 1 }
    : { width: column.width };
}

/** The grid's geometry in the World's units. */
function geometry(kit: GuiKitScope, scrolling: boolean) {
  const t = kit.tokens;
  return {
    row: kit.unit(t.gridRowHeight ?? t.row),
    line: t.gridRules === false ? 0 : kit.unit(t.lineWidth),
    lit: kit.unit(t.litLineWidth),
    inset: kit.unit(t.inset),
    gutter: kit.unit(t.selectionGutter),
    // The scroll bar's column: the bar at its inset on either side.
    bar: scrolling ? kit.unit(3 * t.bar) : 0,
  };
}

export function DataGrid(inputProps: DataGridProps) {
  const props = useGuiKitLayout(inputProps);
  const {
    id: providedId,
    layer = 0,
    columns,
    footer,
    emptyText = "No records",
    layout,
  } = props;
  const id = useEntityId(providedId);
  const kit = useGuiKit();
  const t = kit.tokens;
  const parentSurface = usePanelSurface();
  const virtual = "rowCount" in props;
  const count = virtual ? props.rowCount : props.rows.length;
  const scrolling = count > 0 && (virtual || !!props.scroll);
  const g = useMemo(() => geometry(kit, scrolling), [kit, scrolling]);
  // A body that holds its rows is as tall as they are, or as the empty state
  // in its inset, unless the grid flexes; a scrolling body takes the height
  // it is given.
  const body = scrolling
    ? undefined
    : count > 0
      ? count * g.row
      : kit.unit(t.controlHeight + 2 * t.inset);
  const footerHeight = footer === undefined ? 0 : kit.unit(t.denseRow);

  return (
    <Entity id={id}>
      <PresentationGate open />
      <Style layer={layer} />
      <KitLayout
        kind={LAYOUT_COLUMN}
        {...(body === undefined || layout?.flex
          ? {}
          : { height: g.row + body + footerHeight })}
        {...layout}
      />
      <Font source={kit.font} font_size={kit.fontSize} />
      <Skin theme={kit.theme(parentSurface ? "gridBody" : "gridFrame")} />
      <Children>
        <Entity id={`${id}/table`}>
          <PresentationGate open />
          <Layout kind={LAYOUT_STACK} flex={1} />
          <Children>
            {g.line > 0 && (
              <ColumnLines
                id={`${id}/lines`}
                columns={columns}
                kit={kit}
                g={g}
              />
            )}
            <Entity id={`${id}/header`}>
              <PresentationGate open />
              <Layout kind={LAYOUT_STACK} height={g.row} />
              <Skin theme={kit.theme("gridHeader")} />
              <Children>
                <Cells
                  id={`${id}/header`}
                  columns={columns}
                  header
                  sort={props.sort}
                  trailing={g.bar}
                  kit={kit}
                  g={g}
                />
              </Children>
            </Entity>
            <Body
              id={`${id}/body`}
              count={count}
              emptyText={emptyText}
              grid={props}
              gridId={id}
              kit={kit}
              g={g}
            />
            {g.line > 0 && (
              <Separator
                id={`${id}/bottom-line`}
                tone="quiet"
                layout={{
                  align_y: 1,
                  margin_left: g.gutter,
                  margin_right: g.bar,
                }}
              />
            )}
          </Children>
        </Entity>
        {footer !== undefined && (
          <Row
            gap={0}
            id={`${id}/footer`}
            height={kit.unit(t.denseRow)}
            layout={{ padding_left: g.gutter + g.inset }}
          >
            <TextLine id={`${id}/footer/text`} text={footer} size="small" />
          </Row>
        )}
      </Children>
    </Entity>
  );
}

type Geometry = ReturnType<typeof geometry>;

interface RowContext {
  readonly kit: GuiKitScope;
  readonly g: Geometry;
}

/**
 * The column lines, once for the whole table: a row of the columns' sizes
 * whose every column ends in a quiet line centred on its boundary, except
 * the last unless a scroll bar's column follows.
 */
const ColumnLines = memo(function ColumnLines({
  id: providedId,
  columns,
  g,
}: {
  readonly id: string;
  readonly columns: readonly DataGridColumn[];
  readonly kit: GuiKitScope;
  readonly g: Geometry;
}) {
  const id = useEntityId(providedId);
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Layout kind={LAYOUT_ROW} padding_left={g.gutter} padding_right={g.bar} />
      <Children>
        {columns.map((column, index) => (
          <Entity key={column.key} id={`${id}/${column.key}`}>
            <PresentationGate open />
            <Layout kind={LAYOUT_ROW} {...columnSize(column)} />
            {(index < columns.length - 1 || g.bar > 0) && (
              <Children>
                <Entity id={`${id}/${column.key}/space`}>
                  <PresentationGate open />
                  <Layout kind={LAYOUT_ROW} flex={1} />
                </Entity>
                <Separator
                  id={`${id}/${column.key}/line`}
                  tone="quiet"
                  vertical
                  layout={{ margin_right: -g.line / 2 }}
                />
              </Children>
            )}
          </Entity>
        ))}
      </Children>
    </Entity>
  );
});

/** The body: every row, scrolled rows, a virtual list or the empty state. */
function Body({
  id: providedId,
  count,
  emptyText,
  gridId,
  grid,
  kit,
  g,
}: RowContext & {
  readonly id: string;
  readonly count: number;
  readonly emptyText: string;
  readonly gridId: string;
  readonly grid: DataGridProps;
}) {
  const id = useEntityId(providedId);
  // The body keeps its entity as rows come and go, and a declaration writes
  // only the fields it names, so every form of the body names its padding:
  // rows replacing the empty state must not keep its inset.
  const place = { margin_top: g.row };
  const flush = {
    padding_top: 0,
    padding_right: 0,
    padding_bottom: 0,
    padding_left: 0,
  };
  if (count === 0)
    return (
      <Entity id={id}>
        <PresentationGate open />
        <Layout
          kind={LAYOUT_COLUMN}
          {...place}
          padding_top={g.inset}
          padding_right={g.inset}
          padding_bottom={g.inset}
          padding_left={g.gutter + g.inset}
        />
        <Children>
          <EmptyState id={`${id}/empty`} text={emptyText} />
        </Children>
      </Entity>
    );
  const bar = {
    bar_thickness: kit.unit(kit.tokens.bar),
    bar_inset: kit.unit(kit.tokens.bar),
    bar_end_inset: 0,
  };
  // Pass only the state affecting this row. Keeping an old grid prop on a
  // memoized row would retain the entire previous table and its callbacks.
  const renderRow = (row: DataGridRow) => {
    const editing =
      grid.editingCell?.row === row.key ? grid.editingCell.column : undefined;
    return (
      <GridRow
        key={row.key}
        id={`${gridId}/row/${row.key}`}
        row={row}
        columns={grid.columns}
        selected={grid.selected === row.key}
        focused={
          grid.focusedCell?.row === row.key
            ? grid.focusedCell.column
            : undefined
        }
        editing={editing}
        onCellEdit={editing === undefined ? undefined : grid.onCellEdit}
        focusable={grid.focusableRows ?? true}
        onPress={grid.onRowPress}
        onContextMenu={grid.onRowContextMenu}
        kit={kit}
        g={g}
      />
    );
  };
  if ("rowCount" in grid)
    return (
      <Entity id={id}>
        <PresentationGate open />
        <Layout kind={LAYOUT_STACK} {...place} {...flush} />
        <Skin theme={kit.theme("gridBody")} />
        <VirtualList
          item_count={grid.rowCount}
          item_extent={g.row}
          {...bar}
          renderItem={(index) => {
            const row = grid.row(index);
            return (
              <>
                <Layout kind={LAYOUT_STACK} padding_right={g.bar} />
                <Children>{renderRow(row)}</Children>
              </>
            );
          }}
        />
      </Entity>
    );
  const rows = grid.rows.map(renderRow);
  if (!grid.scroll)
    return (
      <Entity id={id}>
        <PresentationGate open />
        <Layout kind={LAYOUT_COLUMN} {...place} {...flush} />
        <Children>{rows}</Children>
      </Entity>
    );
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Layout kind={LAYOUT_STACK} {...place} {...flush} />
      <Skin theme={kit.theme("gridBody")} />
      <ScrollView
        {...bar}
        {...(grid.scrollRef ? { ref: grid.scrollRef } : {})}
      />
      <Children>
        <Entity id={`${id}/rows`}>
          <PresentationGate open />
          <Layout kind={LAYOUT_COLUMN} padding_right={g.bar} />
          <Children>{rows}</Children>
        </Entity>
      </Children>
    </Entity>
  );
}

interface GridRowProps extends RowContext {
  readonly id: string;
  readonly row: DataGridRow;
  readonly columns: readonly DataGridColumn[];
  readonly selected: boolean;
  readonly focused: string | undefined;
  readonly editing: string | undefined;
  readonly onCellEdit: DataGridProps["onCellEdit"];
  readonly focusable: boolean;
  readonly onPress: DataGridProps["onRowPress"];
  readonly onContextMenu: DataGridProps["onRowContextMenu"];
}

/** Callers may reconstruct rows from fresh status snapshots on every render. */
function sameRow(a: GridRowProps, b: GridRowProps) {
  return (
    a.id === b.id &&
    a.kit === b.kit &&
    a.g === b.g &&
    a.columns === b.columns &&
    a.selected === b.selected &&
    a.focused === b.focused &&
    a.editing === b.editing &&
    a.onCellEdit === b.onCellEdit &&
    a.focusable === b.focusable &&
    a.onPress === b.onPress &&
    a.onContextMenu === b.onContextMenu &&
    (a.row === b.row ||
      (a.row.key === b.row.key &&
        a.columns.every(({ key }) => a.row.cells[key] === b.row.cells[key])))
  );
}

// Values change much more often than the grid structure. Only the text and
// editor leaves read this row's current values, in the same React commit.
const RowValues = createContext<DataGridRow["cells"]>({});

const GridRow = memo(function GridRow({ row, ...props }: GridRowProps) {
  return (
    <RowValues value={row.cells}>
      <RowContent {...props} rowKey={row.key} />
    </RowValues>
  );
}, sameRow);

const RowContent = memo(function RowContent({
  focusable,
  onPress,
  onContextMenu,
  ...cells
}: Omit<GridRowProps, "row"> & { readonly rowKey: string }) {
  const { id, kit, g, rowKey, selected } = cells;
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Layout kind={LAYOUT_STACK} height={g.row} />
      <VariantSkin theme={kit.theme("gridRow")} selected={selected} />
      {!focusable && <Behavior focusable={false} />}
      <Button
        label=""
        selected={selected}
        {...(onPress ? { onPress: () => onPress(rowKey) } : {})}
        {...(onContextMenu
          ? {
              onContextMenu: (event: GuiContextMenuEvent) =>
                onContextMenu(rowKey, event),
            }
          : {})}
      />
      <Children>
        <Cells {...cells} trailing={0} />
      </Children>
    </Entity>
  );
});

/**
 * A row's cells and its bottom line. Cells are as wide as their columns, the
 * gutter before the first, and their text sits the content inset inside the
 * column lines, placed by its margins: a stack aligns its children within
 * its outer box, so padding would push end-aligned text past the line. A
 * header cell adds the sort marker, a focused cell its focus edge, and an
 * editing cell holds the editor instead of its text.
 */
const Cells = memo(function Cells({
  id,
  rowKey = "",
  header = false,
  trailing,
  columns,
  selected = false,
  focused,
  editing,
  sort,
  onCellEdit,
  kit,
  g,
}: RowContext & {
  readonly id: string;
  readonly rowKey?: string;
  readonly columns: readonly DataGridColumn[];
  readonly header?: boolean;
  readonly selected?: boolean;
  readonly focused?: string | undefined;
  readonly editing?: string | undefined;
  readonly sort?: DataGridSort | undefined;
  readonly onCellEdit?: DataGridProps["onCellEdit"];
  /** Space after the last column: the scroll bar's column, where the row spans it. */
  readonly trailing: number;
}) {
  return (
    <>
      <Entity id={`${id}/cells`}>
        <PresentationGate open />
        <Layout
          kind={LAYOUT_ROW}
          padding_left={g.gutter}
          padding_right={trailing}
          padding_bottom={g.line}
        />
        <Children>
          {columns.map((column) => (
            <Cell
              key={column.key}
              cell={`${id}/${column.key}`}
              rowKey={rowKey}
              column={column}
              header={header}
              selected={selected}
              focused={focused === column.key}
              editing={editing === column.key}
              direction={
                sort?.column === column.key ? sort.direction : undefined
              }
              onCellEdit={editing === column.key ? onCellEdit : undefined}
              kit={kit}
              g={g}
            />
          ))}
        </Children>
      </Entity>
      {g.line > 0 && (
        <Separator
          id={`${id}/line`}
          tone="quiet"
          layout={{ align_y: 1, margin_left: g.gutter, margin_right: trailing }}
        />
      )}
    </>
  );
});

/** Keep the other columns intact when focus, editing or sorting changes. */
const Cell = memo(function Cell({
  cell,
  rowKey,
  column,
  header,
  selected,
  focused,
  editing,
  direction,
  onCellEdit,
  kit,
  g,
}: RowContext & {
  readonly cell: string;
  readonly rowKey: string;
  readonly column: DataGridColumn;
  readonly header: boolean;
  readonly selected: boolean;
  readonly focused: boolean;
  readonly editing: boolean;
  readonly direction: DataGridSort["direction"] | undefined;
  readonly onCellEdit: DataGridProps["onCellEdit"];
}) {
  const end = !header && column.align === "end";
  return (
    <Entity id={cell}>
      <PresentationGate open />
      <Layout kind={LAYOUT_STACK} {...columnSize(column)} />
      <Children>
        {editing ? (
          <CellEditor
            id={`${cell}/editor`}
            column={column.key}
            onSubmit={(value) =>
              onCellEdit?.({ row: rowKey, column: column.key }, value)
            }
          />
        ) : (
          <Entity id={`${cell}/label`}>
            <Layout
              kind={LAYOUT_ROW}
              fit_width
              align_y={0}
              {...(end
                ? { align_x: 1, margin_right: g.inset }
                : { align_x: -1, margin_left: g.inset })}
            />
            <Children>
              {header ? (
                <TextLine
                  id={`${cell}/text`}
                  text={column.title}
                  tone="accent"
                  size="small"
                />
              ) : (
                <TextLineFrame
                  id={`${cell}/text`}
                  tone={selected ? "selectedText" : "text"}
                >
                  <CellValue column={column.key} />
                </TextLineFrame>
              )}
              {direction && (
                <Icon
                  id={`${cell}/sort`}
                  icon={
                    direction === "ascending"
                      ? "sortAscending"
                      : "sortDescending"
                  }
                  size={kit.tokens.textBody}
                  layout={{ margin_left: g.inset * SORT_GAP_INSETS }}
                />
              )}
            </Children>
          </Entity>
        )}
        {focused && (
          // The focus edge is centred on the cell's four lines.
          <Entity id={`${cell}/focus`}>
            <PresentationGate open />
            <Layout
              kind={LAYOUT_STACK}
              margin_left={-g.lit / 2}
              margin_right={-g.lit / 2}
              margin_top={-(g.line + g.lit) / 2}
              margin_bottom={-(g.line + g.lit) / 2}
            />
            <Skin theme={kit.theme("cellFocus")} />
          </Entity>
        )}
      </Children>
    </Entity>
  );
});

// A sparse edit also wakes the other consumers in its row. Keep their
// declarations untouched when their own text and typography still match.
const CellText = memo(Text);

function CellValue({ column }: { readonly column: string }) {
  const kit = useGuiKit();
  const values = useContext(RowValues);
  return (
    <CellText
      text={values[column] ?? ""}
      source={kit.font}
      font_size={kit.typeSize("body")}
    />
  );
}

/**
 * The editing cell's text input, filling the cell between its lines in the
 * square text input look; it takes focus when its control is published.
 */
function CellEditor({
  id: providedId,
  column,
  onSubmit,
}: {
  readonly id: string;
  readonly column: string;
  readonly onSubmit: (text: string) => void;
}): ReactNode {
  const id = useEntityId(providedId);
  const kit = useGuiKit();
  const values = useContext(RowValues);
  const focus = useCallback((handle: GuiControlHandle | null) => {
    void handle?.action({ kind: "focus" }).catch(() => {});
  }, []);
  return (
    <Entity id={id}>
      <PresentationGate open />
      <Layout kind={LAYOUT_STACK} />
      <Skin theme={kit.theme("cellEditor")} />
      <TextInput
        text={values[column] ?? ""}
        ref={focus}
        onSubmit={(event) => onSubmit(event.value)}
      />
    </Entity>
  );
}
