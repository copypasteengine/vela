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
func sendKey(_ code: UInt16, _ flags: CGEventFlags = []) { for down in [true,false] { let e = CGEvent(keyboardEventSource:nil,virtualKey:code,keyDown:down)!; e.flags=flags; e.postToPid(pid) }; Thread.sleep(forTimeInterval:0.1) }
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
case "press", "fill", "focus", "scroll":
 activate()
 let matches = elements.filter { texts($0).contains(args[3]) && (command != "fill" || ["AXTextField","AXTextArea"].contains(str($0,kAXRoleAttribute))) }
 let candidates = matches.filter { !["AXStaticText","AXHeading"].contains(str($0,kAXRoleAttribute)) }
 guard let element = candidates.first ?? matches.first else { print("MISSING \(args[3])"); exit(3) }
 _ = AXUIElementPerformAction(element,"AXScrollToVisible" as CFString)
 if command == "press" { let result=AXUIElementPerformAction(element,kAXPressAction as CFString); print("press \(result.rawValue) \(str(element,kAXRoleAttribute))"); if result != .success {exit(4)} }
 if command == "focus" || command == "fill" {
   let result=AXUIElementSetAttributeValue(element,kAXFocusedAttribute as CFString,kCFBooleanTrue)
   guard result == .success else {print("focus \(result.rawValue)");exit(5)}
   if command == "fill" {
     Thread.sleep(forTimeInterval:0.15)
     let board=NSPasteboard.general
     let previous=board.pasteboardItems?.map { item in item.types.compactMap { type in item.data(forType:type).map { (type,$0) } } } ?? []
     board.clearContents(); board.setString(args[4],forType:.string)
     sendKey(0,[.maskCommand]); sendKey(9,[.maskCommand]); Thread.sleep(forTimeInterval:0.2)
     board.clearContents()
     let restored=previous.map { pairs -> NSPasteboardItem in let item=NSPasteboardItem(); for (type,data) in pairs {item.setData(data,forType:type)};return item }
     board.writeObjects(restored)
   }
 }
case "key": activate(); let flags:CGEventFlags = args.count > 4 && args[4] == "ctrlshift" ? [.maskControl,.maskShift] : []; sendKey(UInt16(args[3])!, flags)
case "keyglobal":
 for down in [true,false] { let event=CGEvent(keyboardEventSource:nil,virtualKey:UInt16(args[3])!,keyDown:down)!;event.flags=[.maskControl,.maskShift];event.post(tap:.cghidEventTap); Thread.sleep(forTimeInterval:0.1) }
case "resize":
 if let window=(get(app,kAXWindowsAttribute) as? [AXUIElement])?.first { var size=CGSize(width:Double(args[3])!,height:Double(args[4])!); print(AXUIElementSetAttributeValue(window,kAXSizeAttribute as CFString,AXValueCreate(.cgSize,&size)!).rawValue) }
case "window":
 let windows=CGWindowListCopyWindowInfo([.optionOnScreenOnly,.excludeDesktopElements],kCGNullWindowID) as? [[String:Any]] ?? []
 for w in windows where w[kCGWindowOwnerPID as String] as? Int == Int(pid) && w[kCGWindowLayer as String] as? Int == 0 { print(w[kCGWindowNumber as String]!) }
default: exit(2)
}
