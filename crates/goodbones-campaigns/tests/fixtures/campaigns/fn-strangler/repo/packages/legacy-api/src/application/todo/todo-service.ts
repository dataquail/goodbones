import type UserService = require("../user/user-service");
import { problem } from "../../lib/problem";
import { own } from "../todo/todo-model";

class TodoService {
  // 👋 past the basic plane: require("../billing/plan")
}
TodoService["@require"] = ["bookshelf", "user/user-service", "todo/todo-model", "auth/session"];
export = TodoService;
