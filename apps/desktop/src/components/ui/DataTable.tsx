import type { ReactNode } from "react";
import { cn } from "../../shared/lib/cn";

export interface DataTableColumn<Row> {
  key: string;
  title: ReactNode;
  align?: "left" | "center" | "right";
  width?: string;
  className?: string;
  headerClassName?: string;
  render: (row: Row, index: number) => ReactNode;
}

export interface DataTableProps<Row> {
  columns: DataTableColumn<Row>[];
  rows: Row[];
  rowKey: (row: Row, index: number) => string;
  onRowClick?: (row: Row) => void;
  selectedRowKey?: string | null;
  empty?: ReactNode;
  className?: string;
  compact?: boolean;
}

const alignClass = {
  left: "text-left",
  center: "text-center",
  right: "text-right",
};

export function DataTable<Row>({
  columns,
  rows,
  rowKey,
  onRowClick,
  selectedRowKey,
  empty,
  className,
  compact = false,
}: DataTableProps<Row>) {
  if (rows.length === 0) {
    return (
      <div className={cn("py-10 text-center text-xs text-subtle", className)}>
        {empty ?? t("暂无数据")}
      </div>
    );
  }

  return (
    <div className={cn("w-full overflow-x-auto", className)}>
      <table className="w-full border-collapse text-left">
        <thead>
          <tr className="border-b border-border-subtle bg-muted/50">
            {columns.map((column) => (
              <th
                key={column.key}
                style={column.width ? { width: column.width } : undefined}
                className={cn(
                  "whitespace-nowrap text-[11px] font-semibold uppercase tracking-wider text-subtle",
                  compact ? "px-3 py-2" : "px-4 py-2.5",
                  alignClass[column.align ?? "left"],
                  column.headerClassName,
                )}
              >
                {column.title}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-border-subtle">
          {rows.map((row, index) => {
            const key = rowKey(row, index);
            const selected = selectedRowKey != null && selectedRowKey === key;
            return (
              <tr
                key={key}
                onClick={onRowClick ? () => onRowClick(row) : undefined}
                className={cn(
                  "transition-colors",
                  onRowClick && "cursor-pointer hover:bg-hover/65",
                  selected && "bg-active",
                )}
              >
                {columns.map((column) => (
                  <td
                    key={column.key}
                    className={cn(
                      "align-middle text-xs text-primary",
                      compact ? "px-3 py-2" : "px-4 py-2.5",
                      alignClass[column.align ?? "left"],
                      column.className,
                    )}
                  >
                    {column.render(row, index)}
                  </td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
