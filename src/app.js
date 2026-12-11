/* 发票管家前端逻辑（Tauri 全局 API，无需打包工具） */

const TAURI = window.__TAURI__;
const invokeRaw = TAURI && TAURI.core ? TAURI.core.invoke : null;

const CATEGORY_META = {
  酒店: { emoji: "🏨", cls: "badge-hotel" },
  打车: { emoji: "🚕", cls: "badge-taxi" },
  高铁火车: { emoji: "🚄", cls: "badge-train" },
  飞机: { emoji: "✈️", cls: "badge-flight" },
  其他: { emoji: "📄", cls: "badge-other" },
};

const state = {
  invoices: [],
  stats: null,
  filter: { category: "", status: "", documentType: "", search: "" },
  selected: null,
  previewPage: 0,
  previewRequest: 0,
  previewCache: new Map(),
  importing: false,
  saving: false,
  deleting: false,
  printing: false,
  print: null,
  planCache: new Map(),
  expanded: new Set(),
  engineReady: true,
};

const $ = (selector) => document.querySelector(selector);
const $$ = (selector) => Array.from(document.querySelectorAll(selector));

const els = {};
let searchTimer = null;
let resizeTimer = null;
let zoomNode = null;

document.addEventListener("DOMContentLoaded", init);

function init() {
  cacheElements();
  bindEvents();
  if (!invokeRaw) {
    showEngineBanner("未检测到 Tauri 运行环境，请通过桌面程序启动发票管家。");
    renderAll();
    return;
  }
  checkEngine();
  loadData();
  setupDragDrop();
}

function cacheElements() {
  const ids = [
    "search", "import-btn", "print-btn", "export-jpg-btn", "refresh-btn", "category-nav",
    "invoice-body", "table-wrap", "empty-state", "empty-title", "empty-desc", "empty-import",
    "loading-state", "list-title", "list-subtitle", "content-foot", "side-total",
    "side-confirmed", "side-pending", "engine-banner", "engine-message", "drawer",
    "drawer-backdrop", "drawer-close", "drawer-category", "drawer-type", "drawer-title",
    "drawer-status", "preview-label", "preview-page",
    "preview-img", "preview-empty", "preview-loading", "preview-prev", "preview-next",
    "regenerate-btn", "preview-stage", "meta-strip", "confidence-pill", "notes",
    "f-date", "date-label", "f-category", "f-seller", "f-code", "f-number", "f-amount",
    "f-tax", "f-total", "total-label", "f-item", "delete-btn", "open-btn", "confirm-btn",
    "save-btn", "trips-section", "trips-count", "trips-empty", "trips-wrap", "trips-body",
    "trips-refresh", "side-itinerary", "side-itinerary-amount", "print-one-btn",
    "print-select-all",
    "import-overlay", "import-progress", "import-progress-text", "import-results",
    "import-summary", "import-list", "import-close", "import-done",
    "drop-overlay", "toast-container", "busy-overlay", "busy-title", "busy-desc",
    "confirm-overlay", "confirm-title", "confirm-desc", "confirm-cancel", "confirm-delete",
    "confirm-icon", "print-overlay", "print-close", "printer-select", "printer-refresh",
    "print-items", "print-reset", "print-title", "print-sub", "print-orient", "print-paper",
    "print-paper-img", "print-paper-empty", "print-prev", "print-next", "print-page-indicator",
    "print-hint", "print-cancel", "print-start", "print-color", "print-duplex",
  ];
  for (const id of ids) {
    els[id] = document.getElementById(id);
  }
  els.countAll = document.querySelector('[data-count="all"]');
  els.countPending = document.querySelector('[data-count="pending"]');
  els.navByCategory = new Map(
    $$(".nav-item[data-category]").map((node) => [node.dataset.category, node])
  );
  els.navAll = document.querySelector('.nav-item[data-kind="all"]');
  els.navPending = document.querySelector('.nav-item[data-kind="pending"]');
  els.navItinerary = document.querySelector('.nav-item[data-kind="itinerary"]');
  els.countItinerary = document.querySelector('[data-count="itinerary"]');
}

function bindEvents() {
  els["import-btn"].addEventListener("click", pickAndImport);
  els["empty-import"].addEventListener("click", pickAndImport);
  els["print-btn"].addEventListener("click", openPrintDialog);
  els["print-close"].addEventListener("click", closePrintDialog);
  els["print-cancel"].addEventListener("click", closePrintDialog);
  els["print-start"].addEventListener("click", startPrinting);
  els["print-prev"].addEventListener("click", () => changePrintPage(-1));
  els["print-next"].addEventListener("click", () => changePrintPage(1));
  els["print-reset"].addEventListener("click", resetPrintSuggestions);
  els["print-select-all"].addEventListener("click", toggleSelectAllPrints);
  els["printer-refresh"].addEventListener("click", refreshPrinterList);
  els["print-orient"].addEventListener("click", (event) => {
    const button = event.target.closest("button[data-orient]");
    if (!button || !state.print) return;
    setPrintOrientation(button.dataset.orient === "landscape");
  });
  els["print-color"].addEventListener("click", (event) => {
    const button = event.target.closest("button[data-color]");
    if (!button || !state.print) return;
    setPrintColor(button.dataset.color === "color");
  });
  els["print-duplex"].addEventListener("click", (event) => {
    const button = event.target.closest("button[data-duplex]");
    if (!button || !state.print) return;
    setPrintDuplex(button.dataset.duplex === "duplex");
  });
  els["print-overlay"].addEventListener("click", (event) => {
    if (event.target === els["print-overlay"]) closePrintDialog();
  });
  els["export-jpg-btn"].addEventListener("click", exportAllJpgs);
  els["refresh-btn"].addEventListener("click", () => loadData({ spin: true }));

  els.search.addEventListener("input", () => {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => {
      state.filter.search = els.search.value.trim();
      loadData();
    }, 260);
  });

  els["category-nav"].addEventListener("click", (event) => {
    const item = event.target.closest(".nav-item");
    if (!item) return;
    if (item.dataset.kind === "all") {
      state.filter.category = "";
      state.filter.status = "";
      state.filter.documentType = "";
    } else if (item.dataset.kind === "pending") {
      state.filter.category = "";
      state.filter.status = "pending";
      state.filter.documentType = "";
    } else if (item.dataset.kind === "itinerary") {
      state.filter.category = "";
      state.filter.status = "";
      state.filter.documentType = "itinerary";
    } else {
      state.filter.category = item.dataset.category || "";
      state.filter.status = "";
      state.filter.documentType = "";
    }
    loadData();
  });

  els["drawer-close"].addEventListener("click", closeDrawer);
  els["drawer-backdrop"].addEventListener("click", closeDrawer);
  els["preview-prev"].addEventListener("click", () => changePreviewPage(-1));
  els["preview-next"].addEventListener("click", () => changePreviewPage(1));
  els["preview-img"].addEventListener("click", () => {
    if (els["preview-img"].src) openZoom(els["preview-img"].src);
  });
  els["regenerate-btn"].addEventListener("click", regeneratePreviews);
  els["save-btn"].addEventListener("click", saveInvoice);
  els["confirm-btn"].addEventListener("click", toggleStatus);
  els["trips-refresh"].addEventListener("click", refreshTrips);
  els["delete-btn"].addEventListener("click", deleteSelectedInvoice);
  els["print-one-btn"].addEventListener("click", () => {
    if (state.selected) printSingleInvoice(state.selected.id);
  });
  els["open-btn"].addEventListener("click", openOriginal);

  els["import-close"].addEventListener("click", closeImportModal);
  els["import-done"].addEventListener("click", closeImportModal);
  els["confirm-cancel"].addEventListener("click", () => resolveConfirm(false));
  els["confirm-delete"].addEventListener("click", () => resolveConfirm(true));
  els["confirm-overlay"].addEventListener("click", (event) => {
    if (event.target === els["confirm-overlay"]) resolveConfirm(false);
  });

  window.addEventListener("resize", () => {
    if (state.print && !els["print-overlay"].classList.contains("hidden")) {
      const item = currentPrintItem();
      if (item) fitPrintPaper(item.landscape);
    }
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(layoutTripsTables, 120);
  });

  document.addEventListener("keydown", (event) => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
      event.preventDefault();
      els.search.focus();
      els.search.select();
    } else if (event.key === "Escape") {
      if (!els["print-overlay"].classList.contains("hidden")) {
        closePrintDialog();
      } else if (!els["confirm-overlay"].classList.contains("hidden")) {
        resolveConfirm(false);
      } else if (zoomNode) {
        closeZoom();
      } else if (!els["import-overlay"].classList.contains("hidden")) {
        if (!state.importing) closeImportModal();
      } else if (!els["drawer"].classList.contains("hidden")) {
        closeDrawer();
      }
    }
  });
}

/* ---------------- 数据加载与渲染 ---------------- */

async function invoke(command, args) {
  if (!invokeRaw) throw new Error("未检测到 Tauri 运行环境");
  try {
    return await invokeRaw(command, args || {});
  } catch (error) {
    throw new Error(errorText(error));
  }
}

async function checkEngine() {
  try {
    const status = await invoke("get_engine_status");
    state.engineReady = !!status.ready;
    if (!status.ready) showEngineBanner(status.message);
  } catch (error) {
    showEngineBanner(errorText(error));
  }
}

function showEngineBanner(message) {
  els["engine-message"].textContent = message;
  els["engine-banner"].classList.remove("hidden");
}

async function loadData(options = {}) {
  if (!invokeRaw) {
    renderAll();
    return;
  }
  if (options.spin) els["refresh-btn"].classList.add("spinning");
  try {
    const [invoices, stats] = await Promise.all([
      invoke("list_invoices", {
        category: state.filter.category || null,
        status: state.filter.status || null,
        documentType: state.filter.documentType || null,
        search: state.filter.search || null,
      }),
      invoke("get_stats"),
    ]);
    state.invoices = invoices;
    state.stats = stats;
    renderAll();
  } catch (error) {
    toast(errorText(error), "error");
    els["loading-state"].classList.add("hidden");
  } finally {
    els["refresh-btn"].classList.remove("spinning");
  }
}

function renderAll() {
  renderNav();
  renderTable();
  renderFooter();
}

function renderNav() {
  const stats = state.stats || {
    total: 0,
    pending: 0,
    confirmed: 0,
    itineraries: 0,
    totalAmount: 0,
    itineraryAmount: 0,
    byCategory: {},
  };
  els.countAll.textContent = stats.total || 0;
  els.countPending.textContent = stats.pending || 0;
  els.countItinerary.textContent = stats.itineraries || 0;
  for (const [category, node] of els.navByCategory) {
    const countNode = node.querySelector(".nav-count");
    if (countNode) countNode.textContent = (stats.byCategory && stats.byCategory[category]) || 0;
  }

  els.navAll.classList.toggle(
    "active",
    !state.filter.category && !state.filter.documentType && state.filter.status !== "pending"
  );
  els.navPending.classList.toggle("active", state.filter.status === "pending");
  els.navItinerary.classList.toggle(
    "active",
    state.filter.documentType === "itinerary"
  );
  for (const [category, node] of els.navByCategory) {
    node.classList.toggle("active", state.filter.category === category);
  }

  els["side-total"].textContent = moneyFmt(stats.totalAmount || 0);
  els["side-confirmed"].textContent = stats.confirmed || 0;
  els["side-pending"].textContent = stats.pending || 0;
  const itineraryAmount = Number(stats.itineraryAmount) || 0;
  els["side-itinerary"].classList.toggle("hidden", !(stats.itineraries > 0));
  els["side-itinerary-amount"].textContent = moneyFmt(itineraryAmount);

  let title = "全部发票";
  if (state.filter.status === "pending") title = "待确认发票";
  else if (state.filter.documentType === "itinerary") title = "行程单";
  else if (state.filter.category) title = state.filter.category;
  if (state.filter.search) title += " · 搜索结果";
  els["list-title"].textContent = title;
  els["list-subtitle"].textContent = `${state.invoices.length} 张`;
}

function renderTable() {
  const tbody = els["invoice-body"];
  tbody.textContent = "";
  els["loading-state"].classList.add("hidden");

  const hasRows = state.invoices.length > 0;
  els["table-wrap"].classList.toggle("hidden", !hasRows);
  els["empty-state"].classList.toggle("hidden", hasRows);

  if (!hasRows) {
    const searching =
      state.filter.search ||
      state.filter.category ||
      state.filter.status ||
      state.filter.documentType;
    els["empty-title"].textContent = searching ? "没有找到匹配的发票" : "还没有发票";
    els["empty-desc"].textContent = searching
      ? "试试更换关键词或分类筛选。"
      : "导入 PDF 发票，自动解析号码、金额并归类。";
    els["empty-import"].classList.toggle("hidden", !!searching);
    return;
  }

  const fragment = document.createDocumentFragment();
  for (const invoice of state.invoices) {
    const row = document.createElement("tr");
    row.className = "invoice-row";
    row.dataset.id = String(invoice.id);
    row.addEventListener("click", () => openDrawer(invoice.id));

    row.appendChild(buildExpandCell(invoice));
    row.appendChild(td("cell-date", invoice.invoiceDate || "—", invoice.invoiceDate || "未识别日期"));

    const numberCell = document.createElement("td");
    numberCell.className = "cell-number";
    if (invoice.invoiceNumber) {
      numberCell.textContent = invoice.invoiceNumber;
      numberCell.title = invoice.invoiceNumber;
    } else if (invoice.documentType === "itinerary") {
      numberCell.appendChild(typeTag("行程单"));
      numberCell.title = "行程单（通常不含发票号码）";
    } else {
      numberCell.textContent = "—";
    }
    row.appendChild(numberCell);

    const sellerCell = td("cell-seller", invoice.seller || "—");
    if (invoice.seller) sellerCell.title = invoice.seller;
    row.appendChild(sellerCell);

    const itemCell = document.createElement("td");
    itemCell.className = "cell-item";
    itemCell.textContent = invoiceItemText(invoice);
    itemCell.title = invoiceItemTitle(invoice);
    row.appendChild(itemCell);

    const totalCell = td("num cell-total", invoice.total == null ? "—" : moneyFmt(invoice.total));
    row.appendChild(totalCell);

    const categoryCell = document.createElement("td");
    categoryCell.appendChild(categoryBadge(invoice.category));
    row.appendChild(categoryCell);

    const statusCell = document.createElement("td");
    statusCell.appendChild(statusBadge(invoice.status));
    row.appendChild(statusCell);

    const actionsCell = document.createElement("td");
    actionsCell.className = "cell-actions";
    const deleteButton = document.createElement("button");
    deleteButton.type = "button";
    deleteButton.className = "row-delete";
    deleteButton.title = "删除";
    deleteButton.setAttribute("aria-label", `删除 ${invoice.invoiceNumber || invoice.fileName}`);
    deleteButton.appendChild(trashIcon());
    deleteButton.addEventListener("click", (event) => {
      event.stopPropagation();
      askDeleteInvoice(invoice);
    });
    actionsCell.appendChild(deleteButton);
    row.appendChild(actionsCell);

    if (state.selected && state.selected.id === invoice.id) row.classList.add("selected");
    fragment.appendChild(row);

    if ((invoice.trips || []).length && state.expanded.has(invoice.id)) {
      fragment.appendChild(buildExpandedRow(invoice));
    }
  }
  tbody.appendChild(fragment);
  requestAnimationFrame(layoutTripsTables);
}

const TABLE_COLUMN_COUNT = 9;

function buildExpandCell(invoice) {
  const cell = document.createElement("td");
  cell.className = "cell-expand";
  const trips = invoice.trips || [];
  if (!trips.length) return cell;

  const button = document.createElement("button");
  button.type = "button";
  button.className = "expand-btn";
  button.title = state.expanded.has(invoice.id) ? "收起行程" : `展开 ${trips.length} 笔行程`;
  button.setAttribute("aria-expanded", String(state.expanded.has(invoice.id)));
  if (state.expanded.has(invoice.id)) button.classList.add("open");
  button.appendChild(chevronIcon());
  button.addEventListener("click", (event) => {
    event.stopPropagation();
    if (state.expanded.has(invoice.id)) {
      state.expanded.delete(invoice.id);
    } else {
      state.expanded.add(invoice.id);
    }
    renderTable();
  });
  cell.appendChild(button);
  return cell;
}

function chevronIcon() {
  const namespace = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(namespace, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("fill", "none");
  const path = document.createElementNS(namespace, "path");
  path.setAttribute("d", "M6 3.5L10.5 8 6 12.5");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.8");
  path.setAttribute("stroke-linecap", "round");
  path.setAttribute("stroke-linejoin", "round");
  svg.appendChild(path);
  return svg;
}

function buildExpandedRow(invoice) {
  const row = document.createElement("tr");
  row.className = "expanded-row";
  const cell = document.createElement("td");
  cell.colSpan = TABLE_COLUMN_COUNT;
  const container = document.createElement("div");
  container.className = "expanded-trips";
  container.appendChild(buildTripsTable(invoice.trips || []));
  cell.appendChild(container);
  row.appendChild(cell);
  return row;
}

function buildTripsTable(trips) {
  const table = document.createElement("table");
  table.className = "trips-table";
  const colgroup = document.createElement("colgroup");
  for (const key of ["time", "route", "vehicle", "amount", "filler"]) {
    const col = document.createElement("col");
    col.dataset.col = key;
    colgroup.appendChild(col);
  }
  table.appendChild(colgroup);

  const thead = document.createElement("thead");
  const headRow = document.createElement("tr");
  for (const [label, className] of [
    ["时间", "trip-time"],
    ["行程", ""],
    ["车次", "trip-vehicle"],
    ["金额", "trip-amount"],
    ["", "trip-filler"],
  ]) {
    const th = document.createElement("th");
    if (className) th.className = className;
    th.textContent = label;
    headRow.appendChild(th);
  }
  thead.appendChild(headRow);

  const tbody = document.createElement("tbody");
  tbody.appendChild(renderTripRows(trips));
  table.append(thead, tbody);
  return table;
}

const TRIP_CELL_PADDING = 24;
const TRIP_MIN_ROUTE = 96;

/** 用真实单元格的内容范围测量文字宽度，避免字体/字距差异导致算窄。 */
function measureCellContent(cell) {
  if (!cell) return 0;
  const range = document.createRange();
  range.selectNodeContents(cell);
  const rect = range.getBoundingClientRect();
  const width = rect.width;
  range.detach?.();
  return Math.ceil(width);
}

/**
 * 按内容动态分配行程表列宽：
 * 时间 / 行程 / 车次 / 金额 都贴合内容，剩余宽度交给末尾空白列，
 * 这样车次紧跟行程、金额紧跟车次，不会出现大片空隙，也不会把金额挤出可视区域。
 */
function layoutTripsTable(table) {
  const wrap = table.closest(".trips-wrap, .expanded-trips");
  if (!wrap) return;
  const available = wrap.clientWidth - 2;
  if (available < 140) return;

  const cols = table.querySelectorAll("colgroup col");
  const rows = table.querySelectorAll(":scope > tbody > tr");
  if (cols.length !== 5 || !rows.length) return;

  // 先清空列宽，让单元格回到自然宽度，才能测到真实内容宽度。
  for (const col of cols) col.style.width = "";

  let time = 0;
  let route = 0;
  let vehicle = 0;
  let amount = 0;
  for (const row of rows) {
    if (row.children.length < 4) continue;
    time = Math.max(time, measureCellContent(row.children[0]));
    route = Math.max(route, measureCellContent(row.children[1]));
    vehicle = Math.max(vehicle, measureCellContent(row.children[2]));
    amount = Math.max(amount, measureCellContent(row.children[3]));
  }

  const headerCells = table.querySelectorAll(":scope > thead > tr > th");
  for (let index = 0; index < headerCells.length && index < 4; index += 1) {
    const width = measureCellContent(headerCells[index]);
    if (index === 0) time = Math.max(time, width);
    else if (index === 1) route = Math.max(route, width);
    else if (index === 2) vehicle = Math.max(vehicle, width);
    else if (index === 3) amount = Math.max(amount, width);
  }

  time += TRIP_CELL_PADDING + 2;
  amount += TRIP_CELL_PADDING + 2;
  vehicle += TRIP_CELL_PADDING + 2;

  const maxVehicle = Math.max(150, Math.round(available * 0.38));
  vehicle = Math.min(vehicle, maxVehicle);

  const fixed = time + vehicle + amount;
  let routeWidth = route + TRIP_CELL_PADDING + 2;
  const roomForRoute = available - fixed;
  if (routeWidth > roomForRoute) {
    // 空间不足时优先保证行程可读，必要时压缩车次列。
    const shortage = routeWidth - roomForRoute;
    const shrinkable = Math.max(0, vehicle - 108);
    const shrink = Math.min(shortage, shrinkable);
    vehicle -= shrink;
    routeWidth -= shrink;
    if (routeWidth > available - time - vehicle - amount) {
      routeWidth = Math.max(TRIP_MIN_ROUTE, available - time - vehicle - amount);
    }
  }

  const widths = [time, routeWidth, vehicle, amount];
  const apply = () => {
    cols[0].style.width = `${Math.round(widths[0])}px`;
    cols[1].style.width = `${Math.round(widths[1])}px`;
    cols[2].style.width = `${Math.round(widths[2])}px`;
    cols[3].style.width = `${Math.round(widths[3])}px`;
    const used = widths.reduce((sum, value) => sum + value, 0);
    cols[4].style.width = `${Math.max(0, Math.round(available - used))}px`;
  };

  apply();

  // 校正一轮：按实际溢出量扩列，空间不足时优先压缩行程列。
  const deficits = [0, 0, 0, 0];
  for (const row of rows) {
    for (let index = 0; index < 4; index += 1) {
      const cell = row.children[index];
      if (!cell) continue;
      deficits[index] = Math.max(deficits[index], cell.scrollWidth - cell.clientWidth);
    }
  }

  let spare = available - widths.reduce((sum, value) => sum + value, 0);
  let changed = false;
  for (let index = 0; index < 4; index += 1) {
    if (deficits[index] <= 0) continue;
    const need = deficits[index] + 2;
    const take = Math.min(need, Math.max(0, spare));
    if (take > 0) {
      widths[index] += take;
      spare -= take;
      changed = true;
    }
    // 其它列放不下时，从行程列腾出空间；行程列自身溢出就顺其自然（窄屏时省略）。
    if (take < need && index !== 1) {
      const shortfall = need - take;
      const shrink = Math.min(shortfall, Math.max(0, widths[1] - TRIP_MIN_ROUTE));
      if (shrink > 0) {
        widths[1] -= shrink;
        changed = true;
      }
    }
  }
  if (changed) apply();
}

function layoutTripsTables() {
  for (const table of document.querySelectorAll(".trips-table")) {
    layoutTripsTable(table);
  }
}

function renderTripRows(trips) {
  const fragment = document.createDocumentFragment();
  for (const trip of trips) {
    const row = document.createElement("tr");

    const timeCell = document.createElement("td");
    timeCell.className = "trip-time";
    const dateText = trip.date ? trip.date.slice(5) : "";
    timeCell.textContent = [dateText, trip.time].filter(Boolean).join(" ") || "—";
    if (trip.date) {
      timeCell.title = `${trip.date}${trip.time ? ` ${trip.time}` : ""}`;
    }
    row.appendChild(timeCell);

    const routeCell = document.createElement("td");
    routeCell.className = "trip-route";
    const from = document.createElement("span");
    from.className = "from";
    from.textContent = trip.from || "—";
    const arrow = document.createElement("span");
    arrow.className = "arrow";
    arrow.textContent = "→";
    const to = document.createElement("span");
    to.className = "to";
    to.textContent = trip.to || "—";
    routeCell.append(from, arrow, to);
    routeCell.title = `${trip.from || "—"} → ${trip.to || "—"}`;
    row.appendChild(routeCell);

    const vehicleCell = document.createElement("td");
    vehicleCell.className = "trip-vehicle";
    const tags = [];
    if (trip.vehicle) tags.push(trip.vehicle);
    if (trip.seat) tags.push(trip.seat);
    if (trip.distance != null) tags.push(`${trip.distance} 公里`);
    vehicleCell.textContent = tags.join(" · ") || "—";
    if (tags.length) vehicleCell.title = tags.join(" · ");
    row.appendChild(vehicleCell);

    const amountCell = document.createElement("td");
    amountCell.className = "trip-amount";
    amountCell.textContent = trip.amount == null ? "—" : moneyFmt(trip.amount);
    row.appendChild(amountCell);

    const fillerCell = document.createElement("td");
    fillerCell.className = "trip-filler";
    row.appendChild(fillerCell);

    fragment.appendChild(row);
  }
  return fragment;
}

function renderFooter() {
  const invoiceRows = state.invoices.filter((invoice) => invoice.documentType !== "itinerary");
  const itineraryRows = state.invoices.filter((invoice) => invoice.documentType === "itinerary");
  const total = invoiceRows.reduce((sum, invoice) => sum + (Number(invoice.total) || 0), 0);
  els["content-foot"].textContent = "";
  const left = document.createElement("span");
  let text = `当前列表 ${state.invoices.length} 张 · 发票合计 ${moneyFmt(total)}`;
  if (itineraryRows.length) {
    const itineraryTotal = itineraryRows.reduce(
      (sum, invoice) => sum + (Number(invoice.total) || 0),
      0
    );
    text += ` · 行程单 ${itineraryRows.length} 张 ${moneyFmt(itineraryTotal)}（不计入报销）`;
  }
  left.textContent = text;
  const right = document.createElement("span");
  right.textContent = "原始 PDF 与 JPG 预览仅保存在本机";
  els["content-foot"].append(left, right);
}

function td(className, text, title) {
  const cell = document.createElement("td");
  cell.className = className;
  cell.textContent = text;
  if (title) cell.title = title;
  return cell;
}

function shortItem(item) {
  if (!item) return "—";
  const value = String(item);
  return value.length > 34 ? value.slice(0, 34) + "…" : value;
}

function stayLabel(invoice) {
  if (invoice.nights == null) return "";
  const value = Number(invoice.nights);
  if (!Number.isFinite(value)) return "";
  const amount = Number.isInteger(value) ? String(value) : value.toFixed(1);
  return `${amount} ${invoice.stayUnit || "天"}`;
}

function displayItemName(invoice) {
  const name = invoice.itemName || "";
  const unit = invoice.stayUnit;
  if (
    invoice.category === "酒店" &&
    unit &&
    name.endsWith(unit) &&
    name.length > unit.length + 2
  ) {
    return name.slice(0, -unit.length);
  }
  return name;
}

function invoiceItemText(invoice) {
  const trips = invoice.trips || [];
  if (invoice.documentType === "itinerary") {
    const base = shortItem(displayItemName(invoice));
    return trips.length ? `${base} · ${trips.length} 笔` : base;
  }
  const stay = invoice.category === "酒店" ? stayLabel(invoice) : "";
  if (stay) {
    return `${shortItem(displayItemName(invoice))} · ${stay}`;
  }
  if (trips.length === 1) {
    const trip = trips[0];
    if (trip.from || trip.to) {
      const route = `${trip.from || "—"} → ${trip.to || "—"}`;
      return route.length > 34 ? route.slice(0, 34) + "…" : route;
    }
  }
  if (trips.length > 1) return `${trips.length} 段行程`;
  return shortItem(displayItemName(invoice));
}

function invoiceItemTitle(invoice) {
  const trips = invoice.trips || [];
  if (invoice.documentType === "itinerary" && trips.length) {
    return `${invoice.itemName || "行程单"}（${trips.length} 笔行程）`;
  }
  if (trips.length === 1) {
    const trip = trips[0];
    const parts = [
      trip.vehicle,
      trip.date,
      trip.time,
      trip.seat,
      trip.from && trip.to ? `${trip.from} → ${trip.to}` : "",
    ].filter(Boolean);
    if (parts.length) return parts.join(" · ");
  }
  const stay = invoice.category === "酒店" ? stayLabel(invoice) : "";
  if (stay) return `${displayItemName(invoice) || "住宿"}（${stay}）`;
  return displayItemName(invoice);
}

function categoryBadge(category) {
  const meta = CATEGORY_META[category] || CATEGORY_META["其他"];
  const badge = document.createElement("span");
  badge.className = `badge ${meta.cls}`;
  badge.textContent = `${meta.emoji} ${category || "其他"}`;
  return badge;
}

function statusBadge(status) {
  const pending = status !== "confirmed";
  const badge = document.createElement("span");
  badge.className = `status ${pending ? "status-pending" : "status-confirmed"}`;
  badge.textContent = pending ? "待确认" : "已确认";
  return badge;
}

function typeTag(text) {
  const tag = document.createElement("span");
  tag.className = "type-tag";
  tag.textContent = text;
  return tag;
}

function trashIcon() {
  const namespace = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(namespace, "svg");
  svg.setAttribute("viewBox", "0 0 20 20");
  svg.setAttribute("fill", "none");
  const path = document.createElementNS(namespace, "path");
  path.setAttribute("d", "M3.5 6h13M7.5 6V3.8h5V6m-6.3 0l.8 10.2h5l.8-10.2M8.5 9v4.2m3-4.2v4.2");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", "1.5");
  path.setAttribute("stroke-linecap", "round");
  path.setAttribute("stroke-linejoin", "round");
  svg.appendChild(path);
  return svg;
}

/* ---------------- 详情抽屉 ---------------- */

async function openDrawer(id) {
  let invoice = state.invoices.find((item) => item.id === id);
  if (!invoice) {
    try {
      invoice = await invoke("get_invoice", { id });
    } catch (error) {
      toast(errorText(error), "error");
      return;
    }
  }
  selectInvoice(invoice);
}

function selectInvoice(invoice) {
  state.selected = invoice;
  state.previewPage = 0;
  state.previewRequest += 1;
  state.previewCache.clear();

  for (const row of $$(".invoice-row")) {
    row.classList.toggle("selected", Number(row.dataset.id) === invoice.id);
  }

  const typeLabel = invoice.documentType === "itinerary" ? "行程单" : "发票";
  els["drawer-title"].textContent = invoice.invoiceNumber
    ? `${typeLabel} ${invoice.invoiceNumber}`
    : `${typeLabel} ${invoice.id}`;
  els["drawer-category"].className = `badge ${(CATEGORY_META[invoice.category] || CATEGORY_META["其他"]).cls}`;
  els["drawer-category"].textContent = `${(CATEGORY_META[invoice.category] || CATEGORY_META["其他"]).emoji} ${invoice.category}`;
  els["drawer-type"].classList.toggle("hidden", invoice.documentType !== "itinerary");
  els["date-label"].textContent =
    invoice.documentType === "itinerary" ? "行程日期" : "开票日期";
  els["total-label"].textContent =
    invoice.documentType === "itinerary" ? "金额合计" : "价税合计";
  updateStatusUI(invoice);
  fillForm(invoice);
  renderMeta(invoice);
  renderTrips(invoice);
  renderNotes(invoice);
  renderConfidence(invoice);

  els["drawer"].classList.remove("hidden");
  els["drawer-backdrop"].classList.remove("hidden");
  renderPreview();
}

function closeDrawer() {
  els["drawer"].classList.add("hidden");
  els["drawer-backdrop"].classList.add("hidden");
  state.selected = null;
  state.previewRequest += 1;
  for (const row of $$(".invoice-row")) row.classList.remove("selected");
}

function showsTrips(invoice) {
  return (
    invoice.documentType === "itinerary" ||
    invoice.category === "高铁火车" ||
    invoice.category === "飞机"
  );
}

function renderTrips(invoice) {
  const section = els["trips-section"];
  if (!showsTrips(invoice)) {
    section.classList.add("hidden");
    return;
  }
  section.classList.remove("hidden");

  const trips = Array.isArray(invoice.trips) ? invoice.trips : [];
  els["trips-count"].textContent = trips.length ? `共 ${trips.length} 笔` : "0 笔";
  const hasTrips = trips.length > 0;
  els["trips-wrap"].classList.toggle("hidden", !hasTrips);
  els["trips-empty"].classList.toggle("hidden", hasTrips);
  els["trips-refresh"].disabled = false;

  const body = els["trips-body"];
  body.textContent = "";
  if (!hasTrips) return;
  body.appendChild(renderTripRows(trips));
  requestAnimationFrame(layoutTripsTables);
}

async function refreshTrips() {
  const invoice = state.selected;
  if (!invoice) return;
  const button = els["trips-refresh"];
  button.disabled = true;
  button.textContent = "解析中…";
  try {
    const updated = await invoke("refresh_invoice_trips", { id: invoice.id });
    state.selected = updated;
    replaceInvoice(updated);
    renderTrips(updated);
    renderNotes(updated);
    renderTable();
    const count = (updated.trips || []).length;
    toast(count ? `已解析 ${count} 笔行程` : "仍未解析到行程明细", count ? "success" : "error");
  } catch (error) {
    toast(errorText(error), "error");
  } finally {
    button.disabled = false;
    button.textContent = "重新解析";
  }
}

function fillForm(invoice) {
  els["f-date"].value = invoice.invoiceDate || "";
  els["f-category"].value = CATEGORY_META[invoice.category] ? invoice.category : "其他";
  els["f-seller"].value = invoice.seller || "";
  els["f-code"].value = invoice.invoiceCode || "";
  els["f-number"].value = invoice.invoiceNumber || "";
  els["f-amount"].value = invoice.amount == null ? "" : String(invoice.amount);
  els["f-tax"].value = invoice.tax == null ? "" : String(invoice.tax);
  els["f-total"].value = invoice.total == null ? "" : String(invoice.total);
  els["f-item"].value = invoice.itemName || "";
}

function updateStatusUI(invoice) {
  const pending = invoice.status !== "confirmed";
  els["drawer-status"].className = `status ${pending ? "status-pending" : "status-confirmed"}`;
  els["drawer-status"].textContent = pending ? "待确认" : "已确认";
  els["confirm-btn"].textContent = pending ? "确认无误" : "设为待确认";
}

function renderMeta(invoice) {
  const strip = els["meta-strip"];
  strip.textContent = "";
  const stay = invoice.category === "酒店" ? stayLabel(invoice) : "";

  strip.append(
    chip("类型", invoice.documentType === "itinerary" ? "行程单" : "发票"),
    chip("文件", invoice.fileName || "—", invoice.fileName),
    chip("大小", formatSize(invoice.fileSize)),
    chip("页数", `${invoice.pageCount || invoice.previews.length || 0} 页`)
  );
  if (stay) strip.appendChild(chip("住宿", stay));
  strip.appendChild(chip("导入", invoice.createdAt || "—"));
  if (invoice.sourcePath) {
    const sourceChip = chip("来源", truncatePath(invoice.sourcePath), invoice.sourcePath);
    strip.appendChild(sourceChip);
  }
  const revealChip = document.createElement("span");
  revealChip.className = "chip";
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = "在文件夹中显示";
  button.addEventListener("click", revealOriginal);
  revealChip.appendChild(button);
  strip.appendChild(revealChip);
}

function chip(label, value, title) {
  const node = document.createElement("span");
  node.className = "chip";
  const strong = document.createElement("strong");
  strong.textContent = `${label}：`;
  const span = document.createElement("span");
  span.textContent = value;
  if (title) span.title = title;
  node.append(strong, span);
  return node;
}

function renderNotes(invoice) {
  const container = els.notes;
  container.textContent = "";
  const notes = String(invoice.parseNote || "")
    .split(/[；\n]/)
    .map((note) => note.trim())
    .filter(Boolean);
  if (!notes.length) {
    container.classList.add("hidden");
    return;
  }
  container.classList.remove("hidden");
  for (const note of notes) {
    const node = document.createElement("div");
    const info =
      note.startsWith("分类关键词") ||
      note.startsWith("铁路客票未单列税额") ||
      note.startsWith("行程单") ||
      note.startsWith("已人工校对") ||
      note.startsWith("PDF 没有可提取");
    node.className = `note${info ? " info" : ""}`;
    node.textContent = note;
    container.appendChild(node);
  }
}

function renderConfidence(invoice) {
  const value = Math.max(0, Math.min(1, Number(invoice.confidence) || 0));
  const pill = els["confidence-pill"];
  pill.classList.remove("high", "mid", "low");
  if (String(invoice.parseNote || "").includes("已人工校对")) {
    pill.textContent = "已人工校对";
    return;
  }
  pill.textContent = `解析置信度 ${Math.round(value * 100)}%`;
  pill.classList.add(value >= 0.85 ? "high" : value >= 0.6 ? "mid" : "low");
}

/* ---------------- 预览 ---------------- */

async function renderPreview() {
  const invoice = state.selected;
  if (!invoice) return;
  const pages = invoice.previews || [];
  const img = els["preview-img"];
  const empty = els["preview-empty"];
  const loading = els["preview-loading"];

  els["preview-label"].textContent = "JPG 预览";
  empty.querySelector("span").textContent = "暂无预览图";
  empty.querySelector("small").textContent = "点击“重新渲染”生成 JPG";
  if (!pages.length) {
    img.classList.add("hidden");
    img.removeAttribute("src");
    empty.classList.remove("hidden");
    els["preview-page"].textContent = "—";
    els["preview-prev"].disabled = true;
    els["preview-next"].disabled = true;
    return;
  }

  state.previewPage = Math.max(0, Math.min(state.previewPage, pages.length - 1));
  els["preview-page"].textContent = `${state.previewPage + 1} / ${pages.length}`;
  els["preview-prev"].disabled = state.previewPage <= 0;
  els["preview-next"].disabled = state.previewPage >= pages.length - 1;

  const key = `${invoice.id}:${state.previewPage}`;
  if (state.previewCache.has(key)) {
    img.src = state.previewCache.get(key);
    img.classList.remove("hidden");
    empty.classList.add("hidden");
    loading.classList.add("hidden");
    return;
  }

  const token = ++state.previewRequest;
  loading.classList.remove("hidden");
  try {
    const dataUrl = await invoke("get_preview", { id: invoice.id, page: state.previewPage });
    if (token !== state.previewRequest || !state.selected || state.selected.id !== invoice.id) return;
    state.previewCache.set(key, dataUrl);
    img.src = dataUrl;
    img.classList.remove("hidden");
    empty.classList.add("hidden");
  } catch (error) {
    if (token !== state.previewRequest) return;
    img.classList.add("hidden");
    empty.classList.remove("hidden");
    empty.querySelector("span").textContent = "预览加载失败";
    empty.querySelector("small").textContent = errorText(error);
  } finally {
    if (token === state.previewRequest) loading.classList.add("hidden");
  }
}

function changePreviewPage(delta) {
  const invoice = state.selected;
  if (!invoice || !invoice.previews || !invoice.previews.length) return;
  state.previewPage = Math.max(0, Math.min(state.previewPage + delta, invoice.previews.length - 1));
  renderPreview();
}

/* ---------------- 编辑操作 ---------------- */

async function saveInvoice() {
  const invoice = state.selected;
  if (!invoice || state.saving) return;

  const numbers = {};
  for (const [key, id] of [["amount", "f-amount"], ["tax", "f-tax"], ["total", "f-total"]]) {
    const raw = els[id].value.trim();
    if (raw === "") {
      numbers[key] = null;
    } else {
      const value = Number(raw);
      if (!Number.isFinite(value)) {
        toast("金额字段格式不正确", "error");
        els[id].focus();
        return;
      }
      numbers[key] = value;
    }
  }

  const patch = {
    invoiceCode: els["f-code"].value.trim(),
    invoiceNumber: els["f-number"].value.trim(),
    invoiceDate: els["f-date"].value,
    seller: els["f-seller"].value.trim(),
    amount: numbers.amount,
    tax: numbers.tax,
    total: numbers.total,
    itemName: els["f-item"].value.trim(),
    category: els["f-category"].value,
  };

  state.saving = true;
  els["save-btn"].disabled = true;
  els["save-btn"].textContent = "保存中…";
  try {
    const updated = await invoke("update_invoice", { id: invoice.id, patch });
    state.selected = updated;
    replaceInvoice(updated);
    fillForm(updated);
    renderConfidence(updated);
    renderNotes(updated);
    updateStatusUI(updated);
    els["drawer-category"].className = `badge ${(CATEGORY_META[updated.category] || CATEGORY_META["其他"]).cls}`;
    els["drawer-category"].textContent = `${(CATEGORY_META[updated.category] || CATEGORY_META["其他"]).emoji} ${updated.category}`;
    await loadData();
    toast("修改已保存", "success");
  } catch (error) {
    toast(errorText(error), "error");
  } finally {
    state.saving = false;
    els["save-btn"].disabled = false;
    els["save-btn"].textContent = "保存修改";
  }
}

function replaceInvoice(updated) {
  const index = state.invoices.findIndex((item) => item.id === updated.id);
  if (index >= 0) state.invoices[index] = updated;
}

async function toggleStatus() {
  const invoice = state.selected;
  if (!invoice) return;
  const next = invoice.status === "confirmed" ? "pending" : "confirmed";
  els["confirm-btn"].disabled = true;
  try {
    const updated = await invoke("set_invoice_status", { id: invoice.id, status: next });
    state.selected = updated;
    replaceInvoice(updated);
    updateStatusUI(updated);
    await loadData();
    toast(next === "confirmed" ? "已确认该发票" : "已标记为待确认", "success");
  } catch (error) {
    toast(errorText(error), "error");
  } finally {
    els["confirm-btn"].disabled = false;
  }
}

async function deleteSelectedInvoice() {
  const invoice = state.selected;
  if (invoice) await askDeleteInvoice(invoice);
}

async function askDeleteInvoice(invoice) {
  const label =
    invoice.invoiceNumber ||
    `${invoice.fileName || "该文件"}${
      invoice.invoiceDate ? ` · ${invoice.invoiceDate}` : ""
    }`;
  const ok = await askConfirm({
    title: "删除这张单据？",
    message: `「${label}」将从列表中移除，保存的 PDF 原件和 JPG 预览会一并删除，且无法恢复。`,
    confirmLabel: "删除",
  });
  if (!ok) return;
  await performDelete(invoice.id);
}

async function performDelete(id) {
  if (state.deleting) return;
  state.deleting = true;
  els["confirm-delete"].disabled = true;
  try {
    await invoke("delete_invoice", { id });
    if (state.selected && state.selected.id === id) closeDrawer();
    await loadData();
    toast("已删除", "success");
  } catch (error) {
    toast(errorText(error), "error");
  } finally {
    state.deleting = false;
    els["confirm-delete"].disabled = false;
  }
}

/* ---------------- 打印与导出 ---------------- */

const PRINT_PREFS_KEY = "fapiao.printPrefs";

/** 记住上次选择的彩色／黑白与单双面，下次打印直接沿用。 */
function loadPrintPrefs() {
  const defaults = { color: true, duplex: false };
  try {
    const raw = localStorage.getItem(PRINT_PREFS_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) || {};
    return { color: parsed.color !== false, duplex: parsed.duplex === true };
  } catch (error) {
    return defaults;
  }
}

function savePrintPrefs() {
  if (!state.print) return;
  try {
    localStorage.setItem(
      PRINT_PREFS_KEY,
      JSON.stringify({ color: state.print.color, duplex: state.print.duplex })
    );
  } catch (error) {
    /* 忽略隐私模式下的存储失败 */
  }
}

function renderPrintSettings() {
  if (!state.print) return;
  for (const button of els["print-color"].querySelectorAll("button[data-color]")) {
    button.classList.toggle(
      "active",
      (button.dataset.color === "color") === state.print.color
    );
  }
  for (const button of els["print-duplex"].querySelectorAll("button[data-duplex]")) {
    button.classList.toggle(
      "active",
      (button.dataset.duplex === "duplex") === state.print.duplex
    );
  }
}

function setPrintColor(color) {
  if (!state.print) return;
  state.print.color = color;
  savePrintPrefs();
  renderPrintSettings();
  updatePrintFooter();
}

function setPrintDuplex(duplex) {
  if (!state.print) return;
  state.print.duplex = duplex;
  savePrintPrefs();
  renderPrintSettings();
  updatePrintFooter();
}

async function openPrintDialog(options = {}) {
  const onlyId = options && options.onlyId ? Number(options.onlyId) : null;
  if (state.printing) return;
  if (!onlyId && (!state.stats || !state.stats.total)) {
    toast("还没有可打印的单据", "info");
    return;
  }

  const button = els["print-btn"];
  button.disabled = true;
  busyShow(
    onlyId ? "正在准备打印" : "正在生成打印预览",
    onlyId ? "正在分析这张单据的版面…" : "正在分析每张单据的版面和推荐方向…"
  );
  try {
    let invoices = [];
    let plan = [];

    if (onlyId) {
      // 单独打印：只读取并分析这一张，避免全量扫描。
      const invoice = await invoke("get_invoice", { id: onlyId });
      invoices = [invoice];
      plan = await loadPlan([onlyId]);
    } else {
      // 打印全部：先取列表，再只为还没分析过的单据算版面方向。
      const list = await invoke("list_invoices", {
        category: null,
        status: null,
        documentType: null,
        search: null,
      });
      invoices = list || [];
      const uncached = invoices
        .filter((invoice) => !state.planCache.has(invoice.id))
        .map((invoice) => invoice.id);
      plan = await loadPlan(uncached);
    }

    const printers = await invoke("list_printers");
    const printerList = printers.printers || [];

    const prefs = loadPrintPrefs();
    state.print = {
      printers: printerList,
      printer: printers.defaultPrinter || printerList[0] || "",
      singleMode: !!onlyId,
      color: prefs.color,
      duplex: prefs.duplex,
      items: (invoices || []).map((invoice) => ({
        id: invoice.id,
        invoice,
        landscape: state.planCache.get(invoice.id) === true,
        selected: true,
      })),
      selectedId: onlyId || (invoices && invoices.length ? invoices[0].id : null),
      page: 0,
      cache: new Map(),
    };

    if (!state.print.items.length) {
      toast("还没有可打印的单据", "info");
      return;
    }

    els["printer-select"].textContent = "";
    for (const name of printerList) {
      const option = document.createElement("option");
      option.value = name;
      option.textContent = name;
      els["printer-select"].appendChild(option);
    }
    if (!printerList.length) {
      const option = document.createElement("option");
      option.value = "";
      option.textContent = "未找到打印机";
      els["printer-select"].appendChild(option);
    }
    els["printer-select"].value = state.print.printer;

    els["print-overlay"].classList.remove("hidden");
    els["print-overlay"].querySelector(".print-modal")?.classList.toggle("single", !!onlyId);
    renderPrintSettings();
    renderPrintItems();
    renderPrintPreview();
    updatePrintFooter();
  } catch (error) {
    toast(errorText(error), "error");
  } finally {
    busyHide();
    button.disabled = false;
  }
}

function closePrintDialog() {
  if (state.printing) return;
  els["print-overlay"].classList.add("hidden");
  els["print-overlay"].querySelector(".print-modal")?.classList.remove("single");
  state.print = null;
}

/** 只请求缺失的版面建议，并写入缓存，避免重复解码预览图。 */
async function loadPlan(ids) {
  if (!ids || !ids.length) return [];
  const plan = await invoke("print_plan", { ids });
  for (const entry of plan || []) {
    state.planCache.set(entry.id, entry.suggestedLandscape === true);
  }
  return plan || [];
}

function currentPrintItem() {
  if (!state.print) return null;
  return state.print.items.find((item) => item.id === state.print.selectedId) || null;
}

function renderPrintItems() {
  const container = els["print-items"];
  container.textContent = "";
  if (!state.print) return;

  if (state.print.singleMode) {
    renderPrintPages(container);
    return;
  }

  for (const item of state.print.items) {
    const row = document.createElement("div");
    row.className = "print-item";
    if (item.id === state.print.selectedId) row.classList.add("active");
    if (!item.selected) row.classList.add("unselected");
    row.addEventListener("click", () => {
      state.print.selectedId = item.id;
      state.print.page = 0;
      renderPrintPreview();
    });

    if (!state.print.singleMode) {
      const check = document.createElement("label");
      check.className = "print-check";
      check.title = item.selected ? "取消打印这张" : "勾选打印这张";
      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.checked = !!item.selected;
      checkbox.addEventListener("click", (event) => event.stopPropagation());
      checkbox.addEventListener("change", () => {
        item.selected = checkbox.checked;
        row.classList.toggle("unselected", !item.selected);
        updatePrintFooter();
      });
      check.appendChild(checkbox);
      check.addEventListener("click", (event) => event.stopPropagation());
      row.appendChild(check);
    }

    const thumb = document.createElement("div");
    thumb.className = "print-thumb";
    const placeholder = document.createElement("span");
    placeholder.textContent = "…";
    thumb.appendChild(placeholder);
    loadPrintThumb(item).then((src) => {
      if (!src) return;
      thumb.textContent = "";
      const image = document.createElement("img");
      image.src = src;
      image.alt = "";
      thumb.appendChild(image);
    });

    const body = document.createElement("div");
    body.className = "print-item-body";

    const name = document.createElement("div");
    name.className = "print-item-name";
    name.textContent = printItemTitle(item.invoice);
    name.title = name.textContent;

    const meta = document.createElement("div");
    meta.className = "print-item-meta";
    meta.textContent = [
      item.invoice.category,
      item.invoice.invoiceDate,
      item.invoice.total == null ? "" : moneyFmt(item.invoice.total),
      (item.invoice.previews || []).length
        ? `${item.invoice.previews.length} 页`
        : "无预览",
    ]
      .filter(Boolean)
      .join(" · ");

    const orientation = document.createElement("div");
    orientation.className = "print-item-orient";
    for (const [value, label] of [
      [false, "纵向"],
      [true, "横向"],
    ]) {
      const toggle = document.createElement("button");
      toggle.type = "button";
      toggle.textContent = label;
      if (item.landscape === value) toggle.classList.add("active");
      toggle.addEventListener("click", (event) => {
        event.stopPropagation();
        state.print.selectedId = item.id;
        setPrintOrientation(value);
      });
      orientation.appendChild(toggle);
    }

    body.append(name, meta, orientation);
    row.append(thumb, body);
    container.appendChild(row);
  }
}

/** 单独打印时，左侧列出这一个 PDF 的所有页。 */
function renderPrintPages(container) {
  const item = state.print.items[0];
  if (!item) return;
  const pages = item.invoice.previews || [];

  if (!pages.length) {
    const empty = document.createElement("div");
    empty.className = "print-item";
    empty.textContent = "该单据还没有 JPG 预览，请先在详情中重新渲染";
    container.appendChild(empty);
    return;
  }

  pages.forEach((_, index) => {
    const row = document.createElement("div");
    row.className = "print-item print-page";
    if (index === state.print.page) row.classList.add("active");
    row.addEventListener("click", () => {
      state.print.page = index;
      renderPrintPreview();
      updatePrintFooter();
    });

    const thumb = document.createElement("div");
    thumb.className = "print-page-no";
    thumb.textContent = `第 ${index + 1} 页`;
    loadPageThumb(item, index).then((src) => {
      if (!src) return;
      thumb.textContent = "";
      thumb.classList.add("has-thumb");
      const image = document.createElement("img");
      image.src = src;
      image.alt = `第 ${index + 1} 页`;
      thumb.appendChild(image);
    });

    const body = document.createElement("div");
    body.className = "print-item-body";
    const name = document.createElement("div");
    name.className = "print-item-name";
    name.textContent = `第 ${index + 1} 页`;
    const meta = document.createElement("div");
    meta.className = "print-item-meta";
    meta.textContent = index === 0 ? printItemTitle(item.invoice) : "点击预览此页";
    body.append(name, meta);

    row.append(thumb, body);
    container.appendChild(row);
    if (index === state.print.page) row.scrollIntoView({ block: "nearest" });
  });
}

async function loadPageThumb(item, page) {
  if (!state.print) return null;
  const key = `${item.id}:${page}`;
  if (state.print.cache.has(key)) return state.print.cache.get(key);
  try {
    const dataUrl = await invoke("get_preview", { id: item.id, page });
    if (state.print) state.print.cache.set(key, dataUrl);
    return dataUrl;
  } catch (error) {
    return null;
  }
}

function printItemTitle(invoice) {
  const type = invoice.documentType === "itinerary" ? "行程单" : "发票";
  if (invoice.invoiceNumber) return `${type} ${invoice.invoiceNumber}`;
  return `${type} ${invoice.id}`;
}

async function loadPrintThumb(item) {
  if (!state.print) return null;
  const key = `${item.id}:0`;
  if (state.print.cache.has(key)) return state.print.cache.get(key);
  if (!item.invoice.previews || !item.invoice.previews.length) return null;
  try {
    const dataUrl = await invoke("get_preview", { id: item.id, page: 0 });
    if (state.print) state.print.cache.set(key, dataUrl);
    return dataUrl;
  } catch (error) {
    return null;
  }
}

function renderPrintPreview() {
  const item = currentPrintItem();
  if (!item || !state.print) return;

  const invoice = item.invoice;
  const pages = invoice.previews || [];
  els["print-title"].textContent = printItemTitle(invoice);
  els["print-sub"].textContent = [
    invoice.category,
    invoice.invoiceDate,
    invoice.total == null ? "" : moneyFmt(invoice.total),
    pages.length ? `${pages.length} 页` : "无预览",
  ]
    .filter(Boolean)
    .join(" · ");

  for (const button of els["print-orient"].querySelectorAll("button[data-orient]")) {
    button.classList.toggle(
      "active",
      (button.dataset.orient === "landscape") === item.landscape
    );
  }

  const paper = els["print-paper"];
  paper.classList.toggle("landscape", item.landscape);
  paper.classList.toggle("portrait", !item.landscape);
  fitPrintPaper(item.landscape);

  const image = els["print-paper-img"];
  const empty = els["print-paper-empty"];
  if (!pages.length) {
    state.print.page = 0;
    image.classList.add("hidden");
    image.removeAttribute("src");
    empty.classList.remove("hidden");
    els["print-page-indicator"].textContent = "—";
    els["print-prev"].disabled = true;
    els["print-next"].disabled = true;
    renderPrintItems();
    return;
  }

  state.print.page = Math.max(0, Math.min(state.print.page, pages.length - 1));
  els["print-page-indicator"].textContent = `${state.print.page + 1} / ${pages.length}`;
  els["print-prev"].disabled = state.print.page <= 0;
  els["print-next"].disabled = state.print.page >= pages.length - 1;

  const key = `${item.id}:${state.print.page}`;
  if (state.print.cache.has(key)) {
    image.src = state.print.cache.get(key);
    image.classList.remove("hidden");
    empty.classList.add("hidden");
  } else {
    image.classList.add("hidden");
    empty.classList.remove("hidden");
    empty.textContent = "正在加载预览…";
    const token = (state.print.loadToken || 0) + 1;
    state.print.loadToken = token;
    invoke("get_preview", { id: item.id, page: state.print.page })
      .then((dataUrl) => {
        if (!state.print || state.print.loadToken !== token) return;
        state.print.cache.set(key, dataUrl);
        image.src = dataUrl;
        image.classList.remove("hidden");
        empty.classList.add("hidden");
      })
      .catch((error) => {
        if (!state.print || state.print.loadToken !== token) return;
        empty.textContent = errorText(error);
      });
  }

  renderPrintItems();
}

function fitPrintPaper(landscape) {
  const paper = els["print-paper"];
  const stage = paper.parentElement;
  if (!stage) return;
  const style = window.getComputedStyle(stage);
  const availableWidth =
    stage.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  const availableHeight =
    stage.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
  if (availableWidth <= 0 || availableHeight <= 0) return;

  const ratio = landscape ? 297 / 210 : 210 / 297;
  let width = availableWidth;
  let height = width / ratio;
  if (height > availableHeight) {
    height = availableHeight;
    width = height * ratio;
  }
  paper.style.width = `${Math.max(120, Math.floor(width))}px`;
  paper.style.height = `${Math.max(120, Math.floor(height))}px`;
}

function setPrintOrientation(landscape) {
  const item = currentPrintItem();
  if (!item || !state.print) return;
  item.landscape = landscape;
  renderPrintPreview();
  updatePrintFooter();
}

function changePrintPage(delta) {
  const item = currentPrintItem();
  if (!item || !state.print) return;
  const pages = item.invoice.previews || [];
  if (!pages.length) return;
  state.print.page = Math.max(0, Math.min(state.print.page + delta, pages.length - 1));
  renderPrintPreview();
  updatePrintFooter();
}

function resetPrintSuggestions() {
  if (!state.print) return;
  invoke("print_plan")
    .then((plan) => {
      const suggested = new Map(
        (plan || []).map((entry) => [entry.id, entry.suggestedLandscape === true])
      );
      for (const item of state.print.items) {
        item.landscape = suggested.get(item.id) === true;
      }
      renderPrintPreview();
      updatePrintFooter();
    })
    .catch((error) => toast(errorText(error), "error"));
}

function updatePrintFooter() {
  if (!state.print) return;
  const items = state.print.items;
  const selected = items.filter((item) => item.selected);
  const totalPages = selected.reduce(
    (sum, item) => sum + Math.max(1, (item.invoice.previews || []).length),
    0
  );
  const landscapeCount = selected.filter((item) => item.landscape).length;
  const allSelected = selected.length === items.length;
  const settings = `${state.print.color ? "彩印" : "黑白"} · ${
    state.print.duplex ? "双面" : "单面"
  }`;

  if (state.print.singleMode) {
    const pageCount = selected.length
      ? Math.max(1, (selected[0].invoice.previews || []).length)
      : 1;
    const current = Math.min(pageCount, (state.print.page || 0) + 1);
    els["print-hint"].textContent = `共 ${pageCount} 页 · 第 ${current} 页 · ${
      selected[0] && selected[0].landscape ? "横向" : "纵向"
    } · ${settings}`;
    els["print-start"].textContent = `打印这张（${pageCount} 页）`;
    els["print-select-all"].classList.add("hidden");
  } else {
    els["print-select-all"].classList.remove("hidden");
    els["print-hint"].textContent = allSelected
      ? `共 ${items.length} 张单据 · ${totalPages} 页 · 横向 ${landscapeCount} 张 · ${settings}`
      : `已选 ${selected.length}/${items.length} 张 · ${totalPages} 页 · 横向 ${landscapeCount} 张 · ${settings}`;
    els["print-start"].textContent = allSelected
      ? `打印全部（${items.length}）`
      : `打印选中（${selected.length}）`;
    els["print-select-all"].textContent = allSelected ? "取消全选" : "全选";
  }
  els["print-start"].disabled = selected.length === 0 || state.printing;
}

function toggleSelectAllPrints() {
  if (!state.print) return;
  const allSelected = state.print.items.every((item) => item.selected);
  for (const item of state.print.items) item.selected = !allSelected;
  renderPrintItems();
  renderPrintPreview();
  updatePrintFooter();
}

async function printSingleInvoice(id) {
  await openPrintDialog({ onlyId: id });
}

async function refreshPrinterList() {
  try {
    const printers = await invoke("list_printers");
    const list = printers.printers || [];
    const current = els["printer-select"].value;
    els["printer-select"].textContent = "";
    for (const name of list) {
      const option = document.createElement("option");
      option.value = name;
      option.textContent = name;
      els["printer-select"].appendChild(option);
    }
    if (!list.length) {
      const option = document.createElement("option");
      option.value = "";
      option.textContent = "未找到打印机";
      els["printer-select"].appendChild(option);
    }
    const next = list.includes(current) ? current : printers.defaultPrinter || list[0] || "";
    els["printer-select"].value = next;
    if (state.print) state.print.printer = next;
    toast(list.length ? `已找到 ${list.length} 台打印机` : "未找到打印机", "info", 2600);
  } catch (error) {
    toast(errorText(error), "error");
  }
}

async function startPrinting() {
  if (!state.print || state.printing) return;
  const selected = state.print.items.filter((item) => item.selected);
  if (!selected.length) {
    toast("请先勾选要打印的单据", "info");
    return;
  }

  const printer = els["printer-select"].value || state.print.printer || null;
  if (!printer) {
    toast("请先选择打印机", "error");
    return;
  }

  state.printing = true;
  els["print-start"].disabled = true;
  const settings = `${state.print.color ? "彩印" : "黑白"} · ${state.print.duplex ? "双面" : "单面"}`;
  busyShow("正在打印", "正在以进程内 GDI 逐页发送到打印机…");
  try {
    const summary = await invoke("print_documents", {
      printer,
      color: state.print.color,
      duplex: state.print.duplex,
      items: selected.map((item) => ({
        id: item.id,
        landscape: item.landscape,
      })),
    });
    busyHide();
    if (summary.jobs > 0) {
      toast(
        `已发送 ${summary.jobs} 个打印任务，共 ${summary.pages} 页（${summary.printer} · ${settings}）`,
        "success",
        6000
      );
      closePrintDialog();
    } else {
      toast("没有任务被发送，请检查打印机状态", "error", 7000);
    }
    if (summary.errors && summary.errors.length) {
      toast(`有 ${summary.errors.length} 个问题：${summary.errors[0]}`, "error", 8000);
    }
    if (summary.notices && summary.notices.length) {
      toast(summary.notices[0], "info", 8000);
    }
  } catch (error) {
    busyHide();
    toast(errorText(error), "error", 7000);
  } finally {
    state.printing = false;
    els["print-start"].disabled = false;
  }
}

async function exportAllJpgs() {
  const button = els["export-jpg-btn"];
  if (button.disabled) return;
  button.disabled = true;
  try {
    const report = await invoke("export_all_jpgs");
    if (!report) return;
    if (!report.fileCount) {
      toast(
        report.skipped
          ? "没有找到可导出的预览图，请在发票详情中重新渲染"
          : "还没有可导出的 JPG",
        "info"
      );
      return;
    }
    let message = `已导出 ${report.fileCount} 张 JPG 到 ${report.folder}`;
    if (report.skipped) message += `（${report.skipped} 张缺失已跳过）`;
    toast(message, "success", 6500);
    if (report.errors && report.errors.length) {
      toast(`有 ${report.errors.length} 个文件导出失败`, "error", 5000);
    }
  } catch (error) {
    toast(errorText(error), "error");
  } finally {
    button.disabled = false;
  }
}

/* ---------------- 通用弹窗 ---------------- */

let confirmResolver = null;

function askConfirm({ title, message, confirmLabel = "确定", danger = true }) {
  if (confirmResolver) resolveConfirm(false);
  els["confirm-title"].textContent = title;
  els["confirm-desc"].textContent = message;
  els["confirm-delete"].textContent = confirmLabel;
  els["confirm-delete"].className = danger ? "btn btn-danger" : "btn btn-primary";
  els["confirm-icon"].classList.toggle("hidden", !danger);
  els["confirm-overlay"].classList.remove("hidden");
  setTimeout(() => els["confirm-delete"].focus(), 30);
  return new Promise((resolve) => {
    confirmResolver = resolve;
  });
}

function resolveConfirm(value) {
  if (!confirmResolver) return;
  const resolve = confirmResolver;
  confirmResolver = null;
  els["confirm-overlay"].classList.add("hidden");
  resolve(value);
}

function busyShow(title, description) {
  els["busy-title"].textContent = title;
  els["busy-desc"].textContent = description;
  els["busy-overlay"].classList.remove("hidden");
}

function busyHide() {
  els["busy-overlay"].classList.add("hidden");
}

async function regeneratePreviews() {
  const invoice = state.selected;
  if (!invoice) return;
  const button = els["regenerate-btn"];
  button.disabled = true;
  button.textContent = "渲染中…";
  els["preview-loading"].classList.remove("hidden");
  try {
    const updated = await invoke("regenerate_previews", { id: invoice.id });
    state.selected = updated;
    state.previewPage = 0;
    state.previewCache.clear();
    replaceInvoice(updated);
    renderMeta(updated);
    renderNotes(updated);
    renderPreview();
    await loadData();
    toast("预览已重新生成", "success");
  } catch (error) {
    toast(errorText(error), "error");
    els["preview-loading"].classList.add("hidden");
  } finally {
    button.disabled = false;
    button.textContent = "重新渲染";
  }
}

async function openOriginal() {
  const invoice = state.selected;
  if (!invoice) return;
  try {
    await invoke("open_invoice_file", { id: invoice.id });
  } catch (error) {
    toast(errorText(error), "error");
  }
}

async function revealOriginal() {
  const invoice = state.selected;
  if (!invoice) return;
  try {
    await invoke("reveal_invoice_file", { id: invoice.id });
  } catch (error) {
    toast(errorText(error), "error");
  }
}

/* ---------------- 导入 ---------------- */

async function pickAndImport() {
  if (state.importing) return;
  try {
    const paths = await invoke("pick_pdfs");
    if (paths && paths.length) startImport(paths);
  } catch (error) {
    toast(errorText(error), "error");
  }
}

function setupDragDrop() {
  const webview = TAURI && TAURI.webview && TAURI.webview.getCurrentWebview
    ? TAURI.webview.getCurrentWebview()
    : null;
  if (!webview || !webview.onDragDropEvent) return;
  webview
    .onDragDropEvent((event) => {
      const type = event.payload && event.payload.type;
      if (type === "enter" || type === "over") {
        els["drop-overlay"].classList.remove("hidden");
      } else if (type === "leave") {
        els["drop-overlay"].classList.add("hidden");
      } else if (type === "drop") {
        els["drop-overlay"].classList.add("hidden");
        const allPaths = event.payload.paths || [];
        const paths = allPaths.filter(
          (path) => !path || path.toLowerCase().endsWith(".pdf")
        );
        if (allPaths.length && !paths.length) {
          toast("只支持导入 PDF 文件", "error");
        }
        startImport(paths);
      }
    })
    .catch(() => {});
}

async function startImport(paths) {
  if (!paths || !paths.length) return;
  if (state.importing) {
    toast("正在导入中，请稍候", "info");
    return;
  }
  state.importing = true;
  els["import-overlay"].classList.remove("hidden");
  els["import-progress"].classList.remove("hidden");
  els["import-results"].classList.add("hidden");
  els["import-progress-text"].textContent = `正在处理 ${paths.length} 个文件：解析 PDF 文本、校验重复、逐页渲染 JPG…`;

  try {
    const report = await invoke("import_pdfs", { paths });
    await loadData();
    showImportResults(report);
  } catch (error) {
    els["import-overlay"].classList.add("hidden");
    toast(errorText(error), "error");
  } finally {
    state.importing = false;
  }
}

function showImportResults(report) {
  const results = report.results || [];
  els["import-progress"].classList.add("hidden");
  els["import-results"].classList.remove("hidden");
  els["import-summary"].textContent = `成功 ${report.imported || 0} 张 · 重复 ${
    report.duplicates || 0
  } 张 · 失败 ${report.failed || 0} 张`;

  const list = els["import-list"];
  list.textContent = "";
  if (!results.length) {
    const empty = document.createElement("div");
    empty.className = "import-item error";
    empty.textContent = "没有处理任何文件";
    list.appendChild(empty);
    return;
  }

  for (const result of results) {
    const item = document.createElement("div");
    item.className = `import-item ${result.outcome}`;
    const mark = document.createElement("span");
    mark.className = "import-state";
    mark.textContent = result.outcome === "imported" ? "✓" : result.outcome === "duplicate" ? "=" : "!";
    const body = document.createElement("div");
    body.className = "import-item-body";
    const name = document.createElement("div");
    name.className = "import-item-name";
    name.textContent = result.fileName || result.path;
    name.title = result.fileName || result.path;
    const message = document.createElement("div");
    message.className = "import-item-msg";
    message.textContent = result.message || "";
    message.title = result.message || "";
    body.append(name, message);
    item.append(mark, body);
    if (result.invoiceId) {
      const view = document.createElement("button");
      view.className = "text-btn";
      view.type = "button";
      view.textContent = "查看";
      view.addEventListener("click", () => {
        closeImportModal();
        openDrawer(result.invoiceId);
      });
      item.appendChild(view);
    }
    list.appendChild(item);
  }
}

function closeImportModal() {
  if (state.importing) return;
  els["import-overlay"].classList.add("hidden");
}

/* ---------------- 工具函数 ---------------- */

const moneyFormatter = new Intl.NumberFormat("zh-CN", {
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
});

function moneyFmt(value) {
  const number = Number(value);
  if (!Number.isFinite(number)) return "¥0.00";
  return `¥${moneyFormatter.format(number)}`;
}

function formatSize(bytes) {
  const value = Number(bytes) || 0;
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  return `${(value / 1024 / 1024).toFixed(2)} MB`;
}

function truncatePath(path) {
  const value = String(path);
  if (value.length <= 42) return value;
  return "…" + value.slice(-40);
}

function errorText(error) {
  if (!error) return "未知错误";
  if (typeof error === "string") return error;
  if (error.message) return error.message;
  return String(error);
}

function toast(message, type = "info", timeout = 3600) {
  const node = document.createElement("div");
  node.className = `toast ${type}`;
  const mark = document.createElement("span");
  mark.className = "toast-mark";
  mark.textContent = type === "success" ? "✓" : type === "error" ? "!" : "i";
  const text = document.createElement("span");
  text.textContent = message;
  node.append(mark, text);
  els["toast-container"].appendChild(node);
  setTimeout(() => {
    node.style.opacity = "0";
    node.style.transform = "translateY(6px)";
    node.style.transition = "opacity .2s, transform .2s";
    setTimeout(() => node.remove(), 220);
  }, timeout);
}

function openZoom(src) {
  closeZoom();
  zoomNode = document.createElement("div");
  zoomNode.className = "image-zoom";
  const img = document.createElement("img");
  img.src = src;
  img.alt = "发票大图";
  zoomNode.appendChild(img);
  zoomNode.addEventListener("click", closeZoom);
  document.body.appendChild(zoomNode);
}

function closeZoom() {
  if (zoomNode) {
    zoomNode.remove();
    zoomNode = null;
  }
}
