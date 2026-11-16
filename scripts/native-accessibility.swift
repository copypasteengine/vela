// macOS Accessibility and native keyboard driver for isolated Vela UI acceptance.
import AppKit
import ApplicationServices
let args = CommandLine.arguments
if args.count < 3 { print("usage: pid dump|press|fill|key|resize|window target [value]"); exit(2) }
if let session = CGSessionCopyCurrentDictionary() as? [String:Any], session["CGSSessionScreenIsLocked"] as? Bool == true { print("macOS session is locked; unlock before native UI acceptance"); exit(6) }
let pid = pid_t(args[1])!
let app = AXUIElementCreateApplication(pid)
func get(_ e: AXUIElement, _ key: String) -> CFTypeRef? { var value: CFTypeRef?; return AXUIElementCopyAttributeValue(e, key as CFString, &value) == .success ? value : nil }
func str(_ e: AXUIElement, _ key: String) -> String { get(e, key) as? String ?? "" }
func texts(_ e: AXUIElement) -> [String] { [kAXTitleAttribute,kAXDescriptionAttribute,kAXValueAttribute].map{str(e,$0)} }
var elements: [AXUIElement] = []
func walk(_ e: AXUIElement, _ depth: Int) { if depth > 40 || elements.count > 15000 || elements.contains(where: { CFEqual($0,e) }) {return}; elements.append(e); if let children = get(e,kAXChildrenAttribute) as? [AXUIElement] {for child in children {walk(child,depth+1)}} }
// Only traverse this application's windows; system menu items are irrelevant.
elements.append(app)
for window in (get(app,kAXWindowsAttribute) as? [AXUIElement]) ?? [] { walk(window,0) }
let command = args[2]
func activate() { NSRunningApplication(processIdentifier:pid)?.activate(options:[.activateIgnoringOtherApps]); if let window = (get(app,kAXWindowsAttribute) as? [AXUIElement])?.first { AXUIElementPerformAction(window,kAXRaiseAction as CFString) }; Thread.sleep(forTimeInterval:0.1) }
func sendKey(_ code: UInt16, _ flags: CGEventFlags = [], global: Bool = false) { for down in [true,false] { let e = CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:down)!; e.flags=flags; if global { e.post(tap:.cghidEventTap) } else { e.postToPid(pid) } }; Thread.sleep(forTimeInterval:0.1) }
switch command {
case "dump":
 let rows = elements.enumerated().compactMap { index,e -> [String:Any]? in
   let role=str(e,kAXRoleAttribute); let t=texts(e); if t.allSatisfy({$0.isEmpty}) && !role.contains("TextField") {return nil}
   var row: [String:Any] = ["index":index,"role":role,"title":t[0],"description":t[1],"value":t[2],"enabled":get(e,kAXEnabledAttribute) as? Bool ?? false]
   if ["AXCheckBox", "AXSwitch"].contains(role), let checked = get(e,kAXValueAttribute) as? NSNumber { row["checked"] = checked.boolValue }
   var point = CGPoint.zero; var size = CGSize.zero
   if let position = get(e,kAXPositionAttribute), let dimensions = get(e,kAXSizeAttribute), CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(dimensions) == AXValueGetTypeID(), AXValueGetValue(position as! AXValue,.cgPoint,&point), AXValueGetValue(dimensions as! AXValue,.cgSize,&size) {
     row["frame"] = ["x":point.x,"y":point.y,"width":size.width,"height":size.height]
   }
   return row
 }
 print(String(data:try! JSONSerialization.data(withJSONObject:["trusted":AXIsProcessTrusted(),"postEvents":CGPreflightPostEventAccess(),"rows":rows],options:[.sortedKeys]),encoding:.utf8)!)
case "press", "fill", "focus", "scroll", "press-index", "fill-index", "fill-global-index", "focus-index":
 activate()
 let byIndex = command.hasSuffix("-index")
 let action = command.replacingOccurrences(of:"-index",with:"").replacingOccurrences(of:"-global",with:"")
 let matches = byIndex ? elements.enumerated().filter { $0.offset == Int(args[3]) }.map { $0.element } : elements.filter { texts($0).contains(args[3]) && (action != "fill" || ["AXTextField","AXTextArea"].contains(str($0,kAXRoleAttribute))) }
 let candidates = matches.filter { !["AXStaticText","AXHeading"].contains(str($0,kAXRoleAttribute)) }
 guard let element = candidates.first ?? matches.first else { print("MISSING \(args[3])"); exit(3) }
 _ = AXUIElementPerformAction(element,"AXScrollToVisible" as CFString)
 if action == "press" { let result=AXUIElementPerformAction(element,kAXPressAction as CFString); print("press \(result.rawValue) \(str(element,kAXRoleAttribute))"); if result != .success {exit(4)} }
 if action == "focus" || action == "fill" {
   let result=AXUIElementSetAttributeValue(element,kAXFocusedAttribute as CFString,kCFBooleanTrue)
   guard result == .success else {print("focus \(result.rawValue)");exit(5)}
   if action == "fill" {
     Thread.sleep(forTimeInterval:0.15)
     let board=NSPasteboard.general
     let previous=board.pasteboardItems?.map { item in item.types.compactMap { type in item.data(forType:type).map { (type,$0) } } } ?? []
     board.clearContents(); board.setString(args[4],forType:.string)
     sendKey(0,[.maskCommand],global:command.contains("global")); sendKey(9,[.maskCommand],global:command.contains("global")); Thread.sleep(forTimeInterval:0.2)
     board.clearContents()
     let restored=previous.map { pairs -> NSPasteboardItem in let item=NSPasteboardItem(); for (type,data) in pairs {item.setData(data,forType:type)};return item }
     board.writeObjects(restored)
   }
 }
case "close":
 activate()
 guard let window=(get(app,kAXWindowsAttribute) as? [AXUIElement])?.first,
       let close=get(window,kAXCloseButtonAttribute) else { exit(3) }
 let result=AXUIElementPerformAction(close as! AXUIElement,kAXPressAction as CFString)
 print("close \(result.rawValue)"); if result != .success {exit(4)}
case "key":
 activate()
 let flags:CGEventFlags = args.count > 4 ? (["ctrlshift": [.maskControl,.maskShift], "cmd": [.maskCommand], "cmdshift": [.maskCommand,.maskShift]] as [String:CGEventFlags])[args[4]] ?? [] : []
 sendKey(UInt16(args[3])!, flags)
case "keyglobal":
 if args.count > 4 { activate() }
 let globalFlags:CGEventFlags = args.count > 4 ? (["none": [], "cmd": [.maskCommand], "cmdshift": [.maskCommand,.maskShift]] as [String:CGEventFlags])[args[4]] ?? [] : [.maskControl,.maskShift]
 for down in [true,false] { let event=CGEvent(keyboardEventSource:nil,virtualKey:UInt16(args[3])!,keyDown:down)!;event.flags=globalFlags;event.post(tap:.cghidEventTap); Thread.sleep(forTimeInterval:0.1) }
case "resize":
 if let window=(get(app,kAXWindowsAttribute) as? [AXUIElement])?.first { var size=CGSize(width:Double(args[3])!,height:Double(args[4])!); print(AXUIElementSetAttributeValue(window,kAXSizeAttribute as CFString,AXValueCreate(.cgSize,&size)!).rawValue) }
case "window":
 let windows=CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],kCGNullWindowID) as? [[String:Any]] ?? []
 for w in windows where w[kCGWindowOwnerPID as String] as? Int == Int(pid) && w[kCGWindowLayer as String] as? Int == 0 { print(w[kCGWindowNumber as String]!) }
default: exit(2)
}
